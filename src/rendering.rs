//! A single executable owns the rendering preference. All views of a running
//! pet must use identical WebView2 options, even after a new mode is saved.
mod chime;

use crate::storage;
use serde_json::{json, Value};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder, Wry};
use windows::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
};

const SOFTWARE: &str = "--disable-gpu";
const LEGACY_ARGS: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";

struct Profile {
    low: bool,
    args: String,
    data: Option<PathBuf>,
    settings: PathBuf,
    chime: Option<PathBuf>,
    fixture: bool,
    restarting: AtomicBool,
}

impl Profile {
    fn load(base: &Path, flags: &str, fixture: bool, legacy: bool) -> Self {
        let settings = base.join("backend").join("settings.json");
        // Offline demos never inherit an account's preference.
        let saved = !fixture && storage::read(&settings)["renderMode"] == "low-memory";
        let low = saved || legacy;
        let mut args = flags.to_owned();
        if low && !legacy {
            args.push(' ');
            args.push_str(SOFTWARE);
        }
        Self {
            low,
            args,
            // WebView2 cannot share one browser process between conflicting
            // GPU options. The ledger, settings and outfits stay in backend/.
            data: low.then(|| base.join("WebView2-low-memory")),
            settings,
            chime: (!fixture).then(|| chime::path(base)),
            fixture,
            restarting: AtomicBool::new(false),
        }
    }

    fn check_restart(&self) -> Result<(), String> {
        if self.fixture {
            return Err("演示和测试期间不能重启挂件".into());
        }
        let saved = storage::read(&self.settings);
        match saved["renderMode"].as_str() {
            Some("normal") if self.low => Ok(()),
            Some("low-memory") if !self.low => Ok(()),
            _ => Err("请先保存新的运行模式".into()),
        }
    }
}

type Builder<'a> = WebviewWindowBuilder<'a, Wry, AppHandle>;

pub fn configure<'a>(app: &AppHandle, builder: Builder<'a>) -> Builder<'a> {
    let profile = app.state::<Profile>();
    let builder = builder.additional_browser_args(&profile.args);
    match &profile.data {
        Some(data) => builder.data_directory(data.clone()),
        None => builder,
    }
}

// The pet and the settings preview resolve the same sound ID. Other windows
// only have access to the packaged assets.
pub fn configure_audio<'a>(app: &AppHandle, builder: Builder<'a>) -> Builder<'a> {
    let builder = configure(app, builder);
    let Some(path) = app.state::<Profile>().chime.clone() else {
        return builder;
    };
    builder.on_web_resource_request(move |request, response| {
        if request.uri().path() == "/assets/chimes/update.wav" {
            chime::apply(&path, response);
        }
    })
}

pub fn open_main(
    app: &AppHandle,
    base: &Path,
    fixture: bool,
) -> Result<WebviewWindow, Box<dyn std::error::Error>> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .ok_or("缺少桌宠窗口")?;
    let legacy = env::var(LEGACY_ARGS).is_ok_and(|s| s.trim() == SOFTWARE);
    // Window probes can exercise both real WebView2 configurations from a
    // synthetic profile. A normal launch never accepts the test directory.
    let isolated_probe = fixture
        && env::args().any(|arg| arg == "--self-test")
        && env::var_os("DRAGON_RUST_TEST_DIR")
            .is_some_and(|dir| Path::new(&dir).is_absolute() && Path::new(&dir) == base);
    let mut profile = Profile::load(
        base,
        config
            .additional_browser_args
            .as_deref()
            .unwrap_or_default(),
        fixture && !isolated_probe,
        legacy,
    );
    profile.fixture = fixture;
    if fixture {
        // Only an explicitly isolated integration run may supply a test sound.
        profile.chime = (env::args().any(|arg| arg == "--integration-test")
            && base != app.path().app_local_data_dir()?)
        .then(|| chime::path(base));
    }
    if let Some(path) = &profile.data {
        std::fs::create_dir_all(path)?;
    }
    app.manage(profile);
    Ok(configure_audio(app, WebviewWindowBuilder::from_config(app, config)?).build()?)
}

#[tauri::command]
pub fn render_status(window: WebviewWindow) -> Result<Value, String> {
    if window.label() != "dashboard" {
        return Err("无权查询运行模式".into());
    }
    let profile = window.state::<Profile>();
    Ok(json!({
        "active": if profile.low { "low-memory" } else { "normal" },
        "restartAllowed": !profile.fixture
    }))
}

pub(crate) fn reserve_restart(app: &AppHandle) -> Result<(), String> {
    let profile = app.state::<Profile>();
    if profile.fixture || profile.restarting.swap(true, Ordering::AcqRel) {
        return Err("演示或测试期间、正在重启或更新时无法重复操作。".into());
    }
    Ok(())
}

pub(crate) fn cancel_restart(app: &AppHandle) {
    app.state::<Profile>()
        .restarting
        .store(false, Ordering::Release);
}

#[tauri::command]
pub async fn restart_pet(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "dashboard" {
        return Err("无权重启挂件".into());
    }
    let profile = window.state::<Profile>();
    profile.check_restart()?;
    reserve_restart(window.app_handle())?;
    // Never relaunch a launcher script, inherit a test switch, or allow the
    // webview to supply a path or arguments. Keep the parent up on spawn error.
    let result = env::current_exe().and_then(|exe| {
        let mut child = Command::new(exe);
        child
            .arg("--restart-after")
            .arg(std::process::id().to_string());
        if env::var(LEGACY_ARGS).is_ok_and(|s| s.trim() == SOFTWARE) {
            child.env_remove(LEGACY_ARGS);
        }
        child.spawn()
    });
    if let Err(error) = result {
        profile.restarting.store(false, Ordering::Release);
        return Err(error.to_string());
    }
    window.app_handle().exit(0);
    Ok(())
}

// Let the previous process flush pending preferences and release desktop.lock.
// Waiting by PID only synchronizes lifetimes. It never terminates a process.
pub fn wait_for_restart() -> Result<(), &'static str> {
    let mut args = env::args().skip(1);
    if args.next().as_deref() != Some("--restart-after") {
        return Ok(());
    }
    let pid = args
        .next()
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|&id| id != 0 && id != std::process::id())
        .ok_or("重启参数无效")?;
    unsafe {
        if let Ok(previous) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let status = WaitForSingleObject(previous, 15_000);
            let _ = CloseHandle(previous);
            if status != WAIT_OBJECT_0 {
                return Err("上一个挂件尚未退出，请稍后再次打开大肥龙。");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_first_launch_and_saved_changes_only_apply_on_next_start() {
        let tmp = tempfile::tempdir().unwrap();
        let load = || Profile::load(tmp.path(), "--keep", false, false);
        let first = load();
        assert!(!first.low && first.data.is_none());
        assert_eq!(first.args, "--keep");
        assert!(first.check_restart().is_err());
        storage::write(&first.settings, &json!({"renderMode":"low-memory"})).unwrap();
        assert!(first.check_restart().is_ok());
        assert!(!first.low);
        let low = load();
        assert_eq!(low.args, "--keep --disable-gpu");
        assert!(low.low && low.data.is_some());
        assert!(low.check_restart().is_err());
        assert!(load().low);
        let demo = Profile::load(tmp.path(), "--keep", true, false);
        assert!(!demo.low && demo.check_restart().is_err());
        assert!(demo.chime.is_none());
        assert_eq!(first.chime, low.chime);
        assert_eq!(first.chime.unwrap(), tmp.path().join("sounds/update.wav"));
        storage::write(&low.settings, &json!({"renderMode":"normal"})).unwrap();
        assert!(low.check_restart().is_ok());
        assert!(!load().low);
    }

    #[test]
    fn malformed_config_and_legacy_launcher_do_not_change_saved_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = Profile::load(tmp.path(), "--keep", false, true);
        assert!(profile.low);
        assert!(!profile.settings.exists());
        storage::write(&profile.settings, &json!({"renderMode":"--arbitrary-flag"})).unwrap();
        let safe = Profile::load(tmp.path(), "--keep", false, false);
        assert!(!safe.low);
        assert_eq!(safe.args, "--keep");
        assert!(safe.check_restart().is_err());
    }
}
