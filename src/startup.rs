//! Windows startup for the single-executable Rust build. The login helper
//! and the interactive app share no state with the Electron installation.
mod hosts;
mod registration;
mod watcher;

use crate::{settings, storage};
use serde_json::{json, Value};
use std::{
    env,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub fn reason() -> &'static str {
    match env::args().nth(1).as_deref() {
        Some("--dg-startup=codex") => "codex",
        Some("--dg-startup=login") => "login",
        _ => "manual",
    }
}

// The headless branch deliberately never constructs Tauri or WebView2.
pub fn headless() -> bool {
    if env::args().nth(1).as_deref() != Some("--watch-codex") {
        return false;
    }
    let config: Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri config");
    if let (Some(root), Some(id)) = (dirs::data_local_dir(), config["identifier"].as_str()) {
        let _ = watcher::run(&root.join(id));
    }
    true
}

pub fn allowed(base: &Path) -> bool {
    reason() == "manual" || watcher::allow_auto(base, reason())
}

pub fn desktop_lock(base: &Path) -> std::io::Result<Option<std::fs::File>> {
    watcher::acquire(&base.join("desktop.lock"))
}

pub struct Controller {
    base: PathBuf,
    fixture: bool,
    managed: AtomicBool,
}

impl Controller {
    pub fn new(base: &Path, fixture: bool, mode: &str) -> Self {
        let this = Self {
            base: base.into(),
            fixture,
            managed: AtomicBool::new(!fixture && reason() == "codex"),
        };
        if !fixture && mode == "codex" && reason() == "manual" {
            let _ = watcher::resume(base);
            // Reopen a stopped watcher on a manual launch, but never enroll
            // the user by booting, importing a profile or viewing settings.
            if watcher::registered("codex").unwrap_or(false) {
                let _ = watcher::ensure(base);
            }
        }
        this
    }

    pub fn retain(&self) {
        self.managed.store(false, Ordering::Release);
    }

    pub fn managed(&self) -> bool {
        self.managed.load(Ordering::Acquire)
    }

    pub fn tracker(&self) -> HostLifetime {
        HostLifetime {
            base: self.base.clone(),
            absent_since: None,
        }
    }

    pub fn pause_for_quit(&self, mode: &str) -> Result<(), String> {
        if !self.fixture && mode == "codex" {
            watcher::pause(&self.base)?;
        }
        Ok(())
    }

    pub fn status(&self, mode: &str) -> Value {
        let label = match mode {
            "login" => "登录电脑后静默启动，可从托盘打开管理界面。",
            "codex" => "联动已开启。退出龙娘后，本批 Codex 实例结束前不会自动重开。",
            _ => "需要时手动打开龙娘。",
        };
        if self.fixture {
            return json!({"supported":true, "message":format!("{label}（演示，不修改系统启动项）")});
        }
        let check = || -> Result<(), String> {
            if mode != "manual" && !watcher::registered(mode)? {
                return Err("登录项未生效，请切回手动启动并保存，再选择所需的启动方式。".into());
            }
            if mode == "codex" && !watcher::running(&self.base)? {
                return Err("启动助手未连接，请重新打开大肥龙。".into());
            }
            Ok(())
        };
        match check() {
            Ok(()) => json!({"supported":true,"message":label}),
            Err(msg) => json!({"supported":true,"message":msg,"error":true}),
        }
    }

    // The caller holds settings_write. No UI or settings-state lock is
    // held during registration, the atomic save or a watcher handshake.
    pub fn save(
        &self,
        previous: &Value,
        draft: &Value,
        persist: impl FnOnce() -> Result<Value, String>,
    ) -> Result<Value, String> {
        let mode = settings::startup_mode(draft);
        if self.fixture || settings::startup_mode(previous) == mode {
            return persist();
        }
        let prior = registration::read()?;
        let desired = registration::desired(mode)?;
        let mut written = false;
        let result = (|| {
            registration::set(desired.as_deref())?;
            let saved = persist()?;
            written = true;
            watcher::resume(&self.base)?;
            if mode == "codex" {
                watcher::ensure(&self.base)?;
            }
            self.retain();
            Ok(saved)
        })();
        if let Err(error) = result {
            let restore = registration::set(prior.as_deref());
            let disk = if written {
                storage::write(&self.base.join("backend/settings.json"), previous)
            } else {
                Ok(())
            };
            if let Err(rollback) = restore.and(disk) {
                return Err(format!("{error}。恢复之前的启动方式失败，{rollback}"));
            }
            return Err(error);
        }
        result
    }
}

pub struct HostLifetime {
    base: PathBuf,
    absent_since: Option<Instant>,
}

impl HostLifetime {
    pub fn should_exit(&mut self, follow: bool) -> bool {
        // Share the supervisor's knowledge of minimized/tray hosts. Recheck
        // live processes only while confirming an empty set, never on a
        // stale, missing or malformed snapshot or in independent desktop mode.
        let empty = follow
            && storage::read(&self.base.join("startup/hosts.json"))
                .as_array()
                .is_some_and(Vec::is_empty)
            && watcher::running(&self.base).unwrap_or(false)
            && hosts::Hosts::default()
                .scan()
                .is_ok_and(|ids| ids.is_empty());
        self.observe(follow, empty, Instant::now())
    }
    // A failed scan or a newly seen host cancels the entire countdown.
    fn observe(&mut self, follow: bool, confirmed_empty: bool, now: Instant) -> bool {
        if !follow || !confirmed_empty {
            self.absent_since = None;
            return false;
        }
        now.duration_since(*self.absent_since.get_or_insert(now)) >= Duration::from_secs(3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_three_seconds_of_continuous_confirmed_absence() {
        let mut life = HostLifetime {
            base: PathBuf::new(),
            absent_since: None,
        };
        let now = Instant::now();
        let t = |i| now + Duration::from_secs(i);
        assert!(!life.observe(true, true, t(0)));
        assert!(!life.observe(true, true, t(2)));
        assert!(!life.observe(true, false, t(3)));
        assert!(!life.observe(true, true, t(4)));
        assert!(!life.observe(false, true, t(9)));
        assert!(!life.observe(true, true, t(10)));
        assert!(life.observe(true, true, t(13)));
    }

    #[test]
    fn fixture_stays_off_the_system_and_the_dashboard_retains_an_auto_launch() {
        let tmp = tempfile::tempdir().unwrap();
        let c = Controller::new(tmp.path(), true, "manual");
        let before = json!({"startupMode":"manual"});
        let draft = json!({"startupMode":"codex"});
        assert_eq!(
            c.save(&before, &draft, || Ok(draft.clone())).unwrap(),
            draft
        );
        assert!(c.status("codex")["message"]
            .as_str()
            .unwrap()
            .contains("演示"));
        assert!(c.pause_for_quit("codex").is_ok());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
        c.managed.store(true, Ordering::Release);
        c.retain();
        assert!(!c.managed());
    }
}
