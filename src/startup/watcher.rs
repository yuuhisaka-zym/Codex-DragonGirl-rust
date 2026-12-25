//! The same executable can wait for a desktop host without starting Tauri,
//! opening the ledger, querying accounts or showing the dashboard.
use super::{hosts::Hosts, registration};
use crate::{settings, storage};
use serde_json::{json, Value};
use std::{
    fs::{self, File, TryLockError},
    io::{self, ErrorKind},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

pub(super) fn command(exe: &Path, flag: &str) -> Result<(), String> {
    let mut child = Command::new(exe);
    if let Some(parent) = exe.parent() {
        child.current_dir(parent);
    }
    child
        .arg(flag)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法启动大肥龙联动：{e}"))
}

pub(super) fn registered(mode: &str) -> Result<bool, String> {
    Ok(registration::read()? == registration::desired(mode)?)
}

fn lock(path: &Path) -> io::Result<Option<File>> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

// A liveness query briefly owns an otherwise free lock. Give the real
// owner one retry so a concurrent probe cannot eat a manual launch.
pub(super) fn acquire(path: &Path) -> io::Result<Option<File>> {
    if let Some(file) = lock(path)? {
        return Ok(Some(file));
    }
    thread::sleep(Duration::from_millis(40));
    lock(path)
}

pub(super) fn running(base: &Path) -> Result<bool, String> {
    lock(&base.join("startup/watch.lock"))
        .map(|handle| handle.is_none())
        .map_err(|e| e.to_string())
}

pub(super) fn ensure(base: &Path) -> Result<(), String> {
    fs::create_dir_all(base.join("startup")).map_err(|e| e.to_string())?;
    if running(base)? {
        return Ok(());
    }
    command(
        &std::env::current_exe().map_err(|e| e.to_string())?,
        "--watch-codex",
    )?;
    for _ in 0..40 {
        thread::sleep(Duration::from_millis(50));
        if running(base)? {
            return Ok(());
        }
    }
    Err("未能连接启动助手，请检查程序路径后重试。".into())
}

pub(super) fn tracker(base: &Path) -> Hosts {
    let saved = storage::read(&base.join("startup/hosts.json"));
    let known: Vec<String> = serde_json::from_value(saved).unwrap_or_default();
    Hosts::seeded(&known)
}

pub(super) fn resume(base: &Path) -> Result<(), String> {
    match fs::remove_file(base.join("startup/pause.json")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

pub(super) fn pause(base: &Path) -> Result<(), String> {
    // Record the set that was alive at quit, even if the user started another
    // instance since the last poll. A failed scan errs on the side of pausing.
    let blocked = match tracker(base).scan() {
        Ok(ids) => json!({"hosts":ids}),
        Err(_) => json!({"untilEmpty":true}),
    };
    storage::write(&base.join("startup/pause.json"), &blocked)
}

fn blocked(pause: &Value, hosts: &[String]) -> bool {
    if hosts.is_empty() {
        return false;
    }
    if pause["untilEmpty"] == true {
        return true;
    }
    pause["hosts"].as_array().is_none_or(|ids| {
        ids.iter()
            .filter_map(Value::as_str)
            .any(|id| hosts.iter().any(|host| host == id))
    })
}

fn paused(base: &Path, hosts: &[String]) -> Result<bool, String> {
    let file = base.join("startup/pause.json");
    if !file.try_exists().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    if blocked(&storage::read(&file), hosts) {
        return Ok(true);
    }
    resume(base)?;
    Ok(false)
}

#[derive(Default)]
struct LaunchPolicy {
    hosts: Vec<String>,
    attempts: u8,
    last: Option<Instant>,
    healthy_since: Option<Instant>,
}
impl LaunchPolicy {
    fn launch(&mut self, hosts: &[String], running: bool, paused: bool, now: Instant) -> bool {
        if self.hosts != hosts {
            self.hosts = hosts.to_owned();
            self.attempts = 0;
            self.last = None;
        }
        if running {
            if now.duration_since(*self.healthy_since.get_or_insert(now)) >= Duration::from_secs(60)
            {
                self.attempts = 0;
            }
            return false;
        }
        self.healthy_since = None;
        if hosts.is_empty()
            || paused
            || self.attempts >= 3
            || self
                .last
                .is_some_and(|at| now.duration_since(at) < Duration::from_secs(15))
        {
            return false;
        }
        self.last = Some(now);
        self.attempts += 1;
        true
    }
}

pub(super) fn current(base: &Path, mode: &str) -> bool {
    settings::startup_mode(&storage::read(&base.join("backend/settings.json"))) == mode
        && registered(mode).unwrap_or(false)
}

pub(super) fn allow_auto(base: &Path, mode: &str) -> bool {
    current(base, mode)
        && (mode == "login"
            || (!base.join("startup/pause.json").try_exists().unwrap_or(true)
                && tracker(base).scan().is_ok_and(|ids| !ids.is_empty())))
}

pub(super) fn run(base: &Path) -> Result<(), String> {
    if !current(base, "codex") {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    supervise(
        base,
        || current(base, "codex"),
        || command(&exe, "--dg-startup=codex"),
        || thread::sleep(Duration::from_secs(1)),
    )
}

fn supervise(
    base: &Path,
    mut enabled: impl FnMut() -> bool,
    mut launch: impl FnMut() -> Result<(), String>,
    mut wait: impl FnMut(),
) -> Result<(), String> {
    let dir = base.join("startup");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let Some(_watch_lock) = acquire(&dir.join("watch.lock")).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let mut tracker = tracker(base);
    let mut policy = LaunchPolicy::default();
    let mut previous = None;
    let mut unavailable = 0;
    loop {
        if !enabled() {
            // Never start the UI on an unreadable preference or a stale login
            // command. Recheck once after an atomic settings replacement.
            unavailable += 1;
            if unavailable > 1 {
                break;
            }
        } else {
            unavailable = 0;
            // Inspect ownership before sampling. A user who exits during
            // this scan has until the next tick to finish writing the pause.
            let desktop = lock(&base.join("desktop.lock")).map_or(true, |file| file.is_none());
            if !desktop {
                let pause = storage::read(&dir.join("pause.json"));
                if let Some(ids) = pause.get("hosts") {
                    if let Ok(ids) = serde_json::from_value::<Vec<String>>(ids.clone()) {
                        tracker.include(&ids);
                    }
                }
            }
            if let Ok(ids) = tracker.scan() {
                if previous.as_ref() != Some(&ids)
                    && storage::write(&dir.join("hosts.json"), &json!(ids)).is_ok()
                {
                    previous = Some(ids.clone());
                }
                let held = !desktop && paused(base, &ids).unwrap_or(true);
                if policy.launch(&ids, desktop, held, Instant::now()) {
                    let _ = launch();
                }
            }
        }
        wait();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // This probe uses the actual desktop process/window scan but keeps all
    // files in a temporary directory. It never registers or launches an app.
    #[test]
    #[ignore = "requires a running Codex or ChatGPT desktop window"]
    fn live_host_launch_suppression_pause_and_resume() {
        use std::cell::Cell;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let ui = lock(&base.join("desktop.lock")).unwrap().unwrap();
        let mut ui = Some(ui);
        let tick = Cell::new(0);
        let calls = Cell::new(0);
        supervise(
            base,
            || tick.get() < 4,
            || {
                assert_eq!(tick.get(), 3);
                calls.set(calls.get() + 1);
                Ok(())
            },
            || {
                assert!(running(base).unwrap());
                let t = tick.get();
                if t == 0 {
                    assert!(
                        !tracker(base).scan().unwrap().is_empty(),
                        "no desktop host found"
                    );
                    pause(base).unwrap();
                    drop(ui.take());
                } else if t == 2 {
                    assert!(base.join("startup/pause.json").exists());
                    assert_eq!(calls.get(), 0);
                    resume(base).unwrap();
                }
                tick.set(t + 1);
                assert!(t < 8);
            },
        )
        .unwrap();
        assert_eq!(calls.get(), 1);
        assert!(!running(base).unwrap());
    }

    #[test]
    fn pause_lasts_until_the_original_batch_is_gone_even_after_pid_reuse() {
        let pause = json!({"hosts":["1:100","2:200"]});
        assert!(blocked(&pause, &["2:200".into(), "3:300".into()]));
        assert!(!blocked(&pause, &["1:400".into(), "3:300".into()]));
        assert!(!blocked(&pause, &[]));
        assert!(blocked(&json!({"untilEmpty":true}), &["1:400".into()]));
        assert!(!blocked(&json!({"untilEmpty":true}), &[]));
    }

    #[test]
    fn paused_and_existing_instances_never_launch_and_failures_are_bounded() {
        let mut p = LaunchPolicy::default();
        let now = Instant::now();
        let ids = ["4:100".into()];
        assert!(!p.launch(&[], false, false, now));
        assert!(!p.launch(&ids, true, false, now));
        assert!(!p.launch(&ids, false, true, now));
        for i in 0..3 {
            let time = now + Duration::from_secs(15 * i);
            assert!(p.launch(&ids, false, false, time));
            assert!(!p.launch(&ids, false, false, time + Duration::from_secs(3)));
        }
        assert!(!p.launch(&ids, false, false, now + Duration::from_secs(100)));
        assert!(p.launch(
            &["4:200".into()],
            false,
            false,
            now + Duration::from_secs(101)
        ));
    }

    #[test]
    fn only_one_supervisor_and_only_one_desktop_own_their_locks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("desktop.lock");
        let first = lock(&path).unwrap().unwrap();
        assert!(lock(&path).unwrap().is_none());
        drop(first);
        assert!(lock(&path).unwrap().is_some());
        let path = tmp.path().join("startup/pause.json");
        storage::write(&path, &json!({"hosts":["42:33"]})).unwrap();
        assert!(paused(tmp.path(), &["42:33".into()]).unwrap());
        assert!(!paused(tmp.path(), &["42:56".into()]).unwrap());
        assert!(!path.exists());
    }
}
