//! A foreground update requires a click in the dashboard. Network polling can
//! only report a release. It never stages or starts an installer.
mod download;
pub(crate) use download::http_client;

use crate::{backend::Service, instance::Wake, remote, rendering};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::{self, Command},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Serialize)]
pub struct Progress {
    phase: &'static str,
    version: String,
    received: u64,
    total: u64,
    message: String,
}

impl Progress {
    fn new(phase: &'static str, version: &str) -> Self {
        Self {
            phase,
            version: version.into(),
            received: 0,
            total: 0,
            message: String::new(),
        }
    }

    fn send(&self, app: &AppHandle) {
        *app.state::<ProgressState>().0.lock().unwrap() = self.clone();
        let _ = app.emit_to("dashboard", "rust-update-progress", self);
    }
}

pub struct ProgressState(Mutex<Progress>);
impl Default for ProgressState {
    fn default() -> Self {
        Self(Mutex::new(Progress::new("idle", "")))
    }
}

#[tauri::command]
pub fn rust_update_progress(window: WebviewWindow) -> Result<Progress, String> {
    if window.label() != "dashboard" {
        return Err("只能从管理页查看更新进度。".into());
    }
    let current = window.state::<ProgressState>().0.lock().unwrap().clone();
    Ok(current)
}

#[tauri::command]
pub fn install_rust_update(window: WebviewWindow, version: String) -> Result<(), String> {
    if window.label() != "dashboard"
        || version.starts_with('v')
        || remote::release_number(&version) <= remote::release_number(remote::VERSION)
        || !window.state::<Arc<Service>>().offers_version(&version)
    {
        return Err("请在管理页重新检查 Rust 正式版更新。".into());
    }
    let app = window.app_handle().clone();
    rendering::reserve_restart(&app)?;
    let mut progress = Progress::new("preparing", &version);
    progress.send(&app);
    let worker = app.clone();
    if thread::Builder::new()
        .name("rust-update".into())
        .spawn(move || {
            if let Err(message) = install(&worker, &mut progress) {
                progress.phase = "error";
                progress.message = message;
                progress.send(&worker);
                rendering::cancel_restart(&worker);
            }
        })
        .is_err()
    {
        let mut error = Progress::new("error", &version);
        error.message = "无法启动更新任务，请稍后重试。".into();
        error.send(&app);
        rendering::cancel_restart(&app);
        return Err(error.message);
    }
    Ok(())
}

fn is_installed(local: &Path, exe: &Path) -> bool {
    let root = local.join("Programs").join("DragonGirl-Rust");
    let (Ok(installed), Ok(current)) = (
        root.join("DragonGirl-Rust.exe").canonicalize(),
        exe.canonicalize(),
    ) else {
        return false;
    };
    root.join("Uninstall.exe").is_file() && installed == current
}

// No command-line switch, URL, hash, path or filename comes from the WebView.
fn install(app: &AppHandle, progress: &mut Progress) -> Result<(), String> {
    let local = dirs::data_local_dir().ok_or("无法定位本机安装目录。")?;
    let exe = std::env::current_exe().map_err(|_| "无法定位当前挂件。")?;
    if !is_installed(&local, &exe) {
        return Err("一键更新仅适用于当前用户的安装版。便携版请从发布页手动升级。".into());
    }
    let service = app.state::<Arc<Service>>();
    service.prepare_update()?;
    let base = app
        .path()
        .app_local_data_dir()
        .map_err(|_| "无法定位个人设置目录。")?;
    let dir = base.join("updates");
    fs::create_dir_all(&dir).map_err(|_| "无法创建更新缓存目录。")?;
    let mut setup = tempfile::Builder::new()
        .prefix(PREFIX)
        .suffix(".exe")
        .rand_bytes(24)
        .tempfile_in(&dir)
        .map_err(|_| "无法创建更新缓存文件。")?;
    let version = progress.version.clone();
    let digest = download::fetch(&version, setup.as_file_mut(), |received, total| {
        progress.phase = if received == total {
            "verifying"
        } else {
            "downloading"
        };
        progress.received = received;
        progress.total = total;
        progress.send(app);
    })?;
    let path = setup.into_temp_path();
    // Close the writer, then re-hash from disk while denying writes/deletion.
    // Keep that handle open across CreateProcess and the version handshake.
    let _verified = verified_file(&path, &digest, progress.total)?;
    service.prepare_update()?;
    if !service.offers_version(&version) {
        return Err("最新正式版已变化，请重新检查更新。".into());
    }
    progress.phase = "installing";
    progress.send(app);
    let ticket = Ticket::new(&version)?;
    let mut child = Command::new(&path)
        .current_dir(&dir)
        .args(ticket.args())
        .spawn()
        .map_err(|_| "Windows 无法启动安装程序，原版本仍在运行。")?;
    let since = Instant::now();
    while !ticket.ready.pending() {
        if let Some(status) = child.try_wait().map_err(|_| "无法检查安装程序状态。")? {
            return Err(format!("安装程序未就绪（{status}），原版本仍在运行。"));
        }
        if since.elapsed() >= Duration::from_secs(90) {
            return Err("等待安装程序就绪超时，已取消更新。".into());
        }
        thread::sleep(Duration::from_millis(80));
    }
    if !installing(&base) {
        return Err("安装程序未锁定更新目录，已取消更新。".into());
    }
    // NSIS has already extracted the payload. It cannot commit unless it sees
    // both this go-ahead and the normal exit of this exact process.
    service.prepare_update()?;
    ticket
        .go
        .signal()
        .map_err(|_| "无法确认安装，原版本仍在运行。")?;
    app.exit(0);
    Ok(())
}

fn verified_file(path: &Path, expected: &str, size: u64) -> Result<File, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| "无法锁定已下载的安装包。")?;
    let mut hash = Sha256::new();
    let mut actual = 0;
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|_| "无法读取安装包。")?;
        if n == 0 {
            break;
        }
        actual += n as u64;
        if actual > size {
            return Err("磁盘上的安装包长度不符，已停止更新。".into());
        }
        hash.update(&buf[..n]);
    }
    if actual != size || download::hex(&hash.finalize()) != expected {
        return Err("磁盘上的安装包校验失败，已停止更新。".into());
    }
    Ok(file)
}

struct Ticket {
    pid: u32,
    token: String,
    ready: Wake,
    go: Wake,
}

impl Ticket {
    fn new(version: &str) -> Result<Self, String> {
        let pid = process::id();
        let token = format!("{:032x}", rand::random::<u128>());
        let event = |suffix: &str| {
            let name = HSTRING::from(format!(
                r"Local\DragonGirlRust.Update.{pid}.{token}.{version}.{suffix}"
            ));
            Wake::named(PCWSTR(name.as_ptr())).map_err(|_| "无法创建更新确认事件。")
        };
        Ok(Self {
            pid,
            ready: event("ready")?,
            go: event("go")?,
            token,
        })
    }

    fn args(&self) -> [String; 3] {
        [
            "/S".into(),
            format!("/DGUPDATE={}", self.pid),
            format!("/DGTOKEN={}", self.token),
        ]
    }
}

// A stale lock file is harmless. Only the installer's exclusive open matters.
pub fn installing(base: &Path) -> bool {
    File::open(base.join("update.lock")).is_err_and(|e| e.raw_os_error() == Some(32))
}

const PREFIX: &str = "DragonGirl-Update-";
pub fn clean_downloads(base: &Path) {
    let Ok(entries) = fs::read_dir(base.join("updates")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let ours = name
            .to_str()
            .and_then(|s| s.strip_prefix(PREFIX))
            .and_then(|s| s.strip_suffix(".exe"))
            .is_some_and(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_alphanumeric()));
        if ours && entry.file_type().is_ok_and(|t| t.is_file()) {
            let path = entry.path();
            if fs::remove_file(&path).is_err() {
                // The previous installer can still be returning from Exec.
                let _ = thread::Builder::new()
                    .name("update-cleanup".into())
                    .spawn(move || {
                        thread::sleep(Duration::from_secs(3));
                        let _ = fs::remove_file(path);
                    });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_checksum_is_rechecked_and_setup_stays_write_locked() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("installer");
        fs::write(&file, b"MZ-test").unwrap();
        let hash = download::hex(&Sha256::digest(b"MZ-test"));
        assert!(verified_file(&file, &hash, 8).is_err());
        let locked = verified_file(&file, &hash, 7).unwrap();
        assert!(fs::write(&file, b"changed").is_err());
        drop(locked);
        fs::write(&file, b"changed").unwrap();
        assert!(verified_file(&file, &hash, 7).is_err());
    }

    #[test]
    fn only_installed_copy_is_eligible_and_update_lock_is_live() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let exe = root.join("Programs/DragonGirl-Rust/DragonGirl-Rust.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, []).unwrap();
        assert!(!is_installed(root, &exe));
        fs::write(exe.with_file_name("Uninstall.exe"), []).unwrap();
        assert!(is_installed(root, &exe));
        assert!(!is_installed(root, &root.join("DragonGirl-Rust.exe")));
        let lock = OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(root.join("update.lock"))
            .unwrap();
        assert!(installing(root));
        drop(lock);
        assert!(!installing(root));
    }

    #[test]
    fn cleanup_leaves_personal_files_and_unrelated_installers_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("updates");
        fs::create_dir_all(&dir).unwrap();
        let personal = dir.join("setup.exe");
        fs::write(&personal, b"mine").unwrap();
        let file = tempfile::Builder::new()
            .prefix(PREFIX)
            .suffix(".exe")
            .rand_bytes(24)
            .tempfile_in(&dir)
            .unwrap()
            .into_temp_path()
            .keep()
            .unwrap();
        clean_downloads(tmp.path());
        assert!(!file.exists() && personal.exists());
    }

    #[test]
    fn ticket_is_unique_and_cannot_signal_a_different_request() {
        let ticket = Ticket::new("1.0.5").unwrap();
        let other = Ticket::new("1.0.5").unwrap();
        assert_eq!(ticket.args()[0], "/S");
        assert_eq!(ticket.token.len(), 32);
        ticket.ready.signal().unwrap();
        assert!(!ticket.go.pending() && !other.ready.pending() && ticket.ready.pending());
    }
}
