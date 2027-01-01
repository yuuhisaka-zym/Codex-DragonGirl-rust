//! Native backend. Only trusted Win32 handlers may supply a filesystem path
//! or a host process. Network calls and SQLite work never own the UI state lock.
mod activity;
mod pending;
mod state;
mod workers;
use crate::{
    accounts::{self, Accounts},
    api_usage::ApiUsage,
    dialogs,
    ledger::Ledger,
    native,
    remote::{self, Remote},
    settings::{self, Preferences},
    storage,
    tasks::{Tailer, Tasks},
};
use chrono::Utc;
use serde_json::{json, Value};
use state::State;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

pub type Reply = Result<Value, String>;
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn now() -> i64 {
    Utc::now().timestamp_millis()
}

// Take one consistent SQLite snapshot before the native backend opens an existing
// profile for writing. Repeated starts leave the original rollback copy intact.
fn preserve_ledger(directory: &Path) -> Result<(), String> {
    use rusqlite::{Connection, OpenFlags, MAIN_DB};
    let src = directory.join("usage.sqlite");
    let dst = directory.join("usage.before-native-v1.sqlite");
    if !src.exists() || dst.is_file() {
        return Ok(());
    }
    let make = || -> Result<(), Box<dyn std::error::Error>> {
        let db = Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        // Read-only verification of a WAL snapshot may create -shm and -wal
        // companions. Keep them with the staged file until verification ends.
        let staging = tempfile::tempdir_in(directory)?;
        let temp = tempfile::NamedTempFile::new_in(staging.path())?;
        db.backup(MAIN_DB, temp.path(), None)?;
        let check = Connection::open_with_flags(temp.path(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let result: String = check.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if result != "ok" {
            return Err("账本完整性检查失败".into());
        }
        drop(check);
        temp.persist_noclobber(dst)?;
        Ok(())
    };
    make().map_err(|e| format!("无法保留原账本备份，尚未启动原生采集。{e}"))
}

#[test]
fn upgrade_keeps_the_first_ledger_for_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let db = rusqlite::Connection::open(dir.path().join("usage.sqlite")).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL;CREATE TABLE probe(id INTEGER); INSERT INTO probe VALUES (1);",
    )
    .unwrap();
    preserve_ledger(dir.path()).unwrap();
    db.execute("INSERT INTO probe VALUES (2)", []).unwrap();
    preserve_ledger(dir.path()).unwrap();
    assert!(fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .all(|e| !e.file_name().to_string_lossy().starts_with(".tmp")));
    let old = rusqlite::Connection::open(dir.path().join("usage.before-native-v1.sqlite")).unwrap();
    assert_eq!(
        old.query_row("SELECT count(*) FROM probe", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

pub struct Service {
    app: AppHandle,
    pub(crate) startup: crate::startup::Controller,
    pub directory: PathBuf,
    pub fixture: bool,
    sync_preferences: bool,
    pub ready: AtomicBool,
    stopping: AtomicBool,
    paused: AtomicBool,
    resume: AtomicBool,
    api_resume: AtomicBool,
    activity_requests: activity::ActivityRequests,
    rescan: AtomicBool,
    state: Mutex<State>,
    settings_write: Mutex<()>,
    pending: pending::PendingSettings,
    publish_gate: Mutex<()>,
    ledger: Mutex<Ledger>,
    meals: Mutex<Vec<Value>>,
    accounts: Mutex<Accounts>,
    standby: Accounts,
    api: Mutex<ApiUsage>,
    remote: Mutex<Remote>,
    events: mpsc::SyncSender<(String, Value)>,
    test_dir: Mutex<Option<tempfile::TempDir>>,
}
impl Service {
    pub(crate) fn seed_update_fixture(&self) {
        if self.fixture && crate::integration::active(&self.app) {
            let mut remote = self.remote.lock().unwrap();
            remote.seed_update_fixture();
            self.drain_remote(&mut remote);
        }
    }
    // Only exercised by the isolated packaged WebView test, never registered as an IPC command.
    pub(crate) fn seed_wait_fixture(&self) {
        if !self.fixture || !crate::integration::active(&self.app) {
            return;
        }
        {
            let mut state = self.state();
            let Some(first) = state.instances.first() else {
                return;
            };
            let mut events = vec![
                json!({"status":"wait","event":"question","thread":"example","home":first["id"],
                       "time":now()-1000,"name":"<示例> 整理项目","request":"q1"}),
                json!({"status":"wait","event":"approval","thread":"example","home":first["id"],
                       "time":now(),"name":"生成测试报告","request":"a1"}),
            ];
            state.tasks.update_waits(&mut events, false, false, false);
        }
        self.publish();
    }

    pub fn start(app: AppHandle, base: &Path, fixture: bool) -> Result<Arc<Self>, String> {
        let since = now();
        let tmp = if fixture {
            Some(tempfile::tempdir().map_err(|e| e.to_string())?)
        } else {
            None
        };
        let directory = tmp
            .as_ref()
            .map(|d| d.path().to_owned())
            .unwrap_or_else(|| base.join("backend"));
        fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        if !fixture {
            preserve_ledger(&directory)?;
        }
        let prefs = Preferences::load(&directory)?;
        let startup =
            crate::startup::Controller::new(base, fixture, settings::startup_mode(&prefs.settings));
        let mut ledger = Ledger::open(&directory, fixture)?;
        ledger.configure(&prefs.settings);
        let mut accounts = Accounts::new(&directory, fixture);
        let mut instances = accounts.discover(&prefs.settings, &Value::Null);
        if fixture {
            accounts.refresh(&instances, &Value::Null, true);
            instances = accounts.discover(&prefs.settings, &Value::Null);
        }
        let mut remote = Remote::new(&directory, fixture);
        if prefs.settings["startupUpdateReminder"] == true {
            remote.check_on_startup();
        }
        let api = ApiUsage::new(&directory, fixture);
        let mut state = State::new(prefs, instances, remote.reminders());
        state.select();
        if fixture {
            state.log = ledger.scan(&state.instances, state.zone().name())?;
        }
        let (events, rx) = mpsc::sync_channel(64);
        let service = Arc::new(Self {
            app,
            startup,
            meals: Mutex::new(
                storage::read(&directory.join("meal-reminders.json"))
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            ),
            directory,
            fixture,
            sync_preferences: !fixture || std::env::args().any(|a| a == "--demo"),
            ready: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            resume: AtomicBool::new(false),
            api_resume: AtomicBool::new(false),
            activity_requests: activity::ActivityRequests::default(),
            rescan: AtomicBool::new(true),
            state: Mutex::new(state),
            settings_write: Mutex::new(()),
            pending: pending::PendingSettings::default(),
            publish_gate: Mutex::new(()),
            ledger: Mutex::new(ledger),
            standby: accounts.reader(),
            accounts: Mutex::new(accounts),
            api: Mutex::new(api),
            remote: Mutex::new(remote),
            events,
            test_dir: Mutex::new(tmp),
        });
        service.workers(since, rx);
        Ok(service)
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    pub fn interactive(&self) -> bool {
        self.sync_preferences
    }
    fn stopped(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }
    fn emit(&self, name: &str, v: &Value) {
        if !self.stopped() {
            self.dispatch(&self.app, name, v)
        }
    }
    fn publish(&self) {
        // Deduplication and dispatch must have the same order. An earlier
        // snapshot arriving after a newer one could otherwise persist forever.
        let _gate = self.publish_gate.lock().unwrap();
        if self.stopped() {
            return;
        }
        let dashboard = self.app.get_webview_window("dashboard").is_some();
        let (menu, pet, snapshot, binding, waits) = {
            let mut s = self.state();
            s.select();
            let menu = s.menu();
            let pet = s.pet();
            let binding = s.binding();
            // Keep conversation names out of the general pet/dashboard payloads.
            let waits = s.tasks.waits(&s.instances);
            let updated_waits = (s.last_waits != waits).then(|| {
                s.last_waits = waits.clone();
                waits
            });
            let changed_binding = binding != s.last_binding;
            if changed_binding {
                s.last_binding = binding.clone();
            }
            let changed_menu = menu != s.last_menu;
            let changed_pet = pet != s.last_pet;
            if changed_menu {
                s.last_menu = menu.clone()
            }
            if changed_pet {
                s.last_pet = pet.clone()
            }
            (
                changed_menu.then_some(menu),
                changed_pet.then_some(pet),
                dashboard.then(|| s.snapshot()),
                changed_binding.then_some(binding),
                updated_waits,
            )
        };
        if let Some(rows) = waits {
            let _ = self.app.run_on_main_thread(move || {
                native::edit(|d| d.update_waits(rows));
            });
        }
        if let Some(binding) = binding.filter(|_| self.sync_preferences) {
            let _ = self
                .app
                .run_on_main_thread(move || native::edit(|d| d.apply_binding(&binding)));
        }
        if let Some(menu) = menu {
            self.emit("menu", &menu)
        }
        if let Some(pet) = pet {
            self.emit("pet-state", &pet)
        }
        if let Some(snapshot) = snapshot {
            self.emit("snapshot", &snapshot)
        }
    }
    pub fn notify(&self, method: &str, params: Value) {
        if self.sync_preferences && !self.stopped() {
            // Power events must not wait behind slow file I/O or get lost on
            // a full queue. No lock or network operation on the window thread.
            match method {
                "mode" | "follow-offset" => self.queue_setting(method, params),
                "suspend" => self.paused.store(true, Ordering::Release),
                "resume" => {
                    self.resume.store(true, Ordering::Release);
                    self.api_resume.store(true, Ordering::Release);
                    self.rescan.store(true, Ordering::Release);
                    self.paused.store(false, Ordering::Release);
                }
                _ => {
                    let _ = self.events.try_send((method.to_owned(), params));
                }
            }
        }
    }
    pub fn offers_version(&self, version: &str) -> bool {
        !self.fixture && self.remote.lock().unwrap().offers_version(version)
    }
    pub fn prepare_update(&self) -> Result<(), String> {
        let _writer = self.settings_write.lock().unwrap();
        if self.fixture || self.stopped() || !self.ready.load(Ordering::Acquire) {
            return Err("挂件尚未就绪，请稍后重试。".into());
        }
        self.flush_pending_locked()
            .map_err(|e| format!("未能保存个人设置，已取消更新。{e}"))?;
        Ok(())
    }
    pub fn pause_for_quit(&self) -> Result<(), String> {
        let _writer = self.settings_write.lock().unwrap();
        let mode = settings::startup_mode(&self.state().prefs.settings);
        self.startup.pause_for_quit(mode)
    }
    pub fn shutdown(&self) {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        self.ready.store(false, Ordering::Release);
        self.standby.cancel();
        self.flush_pending();
        // Settings commits are atomic and synchronous. SQLite recovers any
        // interrupted scan in its own transaction on the next start.
        drop(self.test_dir.lock().unwrap().take());
    }
    fn change(&self, key: &str, value: &Value) -> Reply {
        // Persist outside the hot state lock. Serialize writers so a tray
        // change cannot roll back a simultaneous settings or equipment save.
        let (result, flushed) = {
            let writer = self.settings_write.lock().unwrap();
            let flushed = self.flush_pending_locked()?;
            let mut prefs = self.state().prefs.clone();
            let update = if matches!(key, "settings" | "replace-settings") && value.is_object() {
                let previous = prefs.settings.clone();
                self.startup.save(&previous, value, || {
                    prefs.change(&self.directory, key, value, self.fixture)
                })
            } else {
                prefs.change(&self.directory, key, value, self.fixture)
            };
            let result = match update {
                Ok(value) => value,
                Err(error) => {
                    drop(writer);
                    if flushed {
                        self.publish();
                    }
                    return Err(error);
                }
            };
            let profiles = if matches!(key, "settings" | "replace-settings" | "add-home") {
                let s = self.state();
                let changed = !s.same_profiles(&prefs.settings);
                let host = s.host.clone();
                drop(s);
                changed.then(|| self.standby.reader().discover(&prefs.settings, &host))
            } else {
                None
            };
            let mut s = self.state();
            s.prefs = prefs;
            s.apply_update_preferences();
            if let Some(items) = profiles {
                s.apply_profiles(items);
            }
            (result, flushed)
        };
        if flushed || key != "import-settings" {
            if matches!(key, "settings" | "replace-settings" | "add-home") {
                self.rescan.store(true, Ordering::Release);
            }
            self.publish();
        }
        Ok(result)
    }
    fn command(&self, key: &str, v: &Value) -> Reply {
        match key {
            "snapshot" => Ok(self.state().snapshot()),
            "refresh" => self.refresh(),
            "account-activity" => self.activity(v),
            "report" => {
                let zone = self.state().zone();
                self.ledger.lock().unwrap().report(v, zone.name())
            }
            "default-settings" => Ok(settings::normalize(&Value::Null)),
            "normalize-settings" => Ok(settings::normalize(v)),
            "startup-status" => {
                let mode = settings::startup_mode(&self.state().prefs.settings);
                Ok(self.startup.status(mode))
            }
            "select-character" | "dragon-equipment" | "appearance" | "settings"
            | "replace-settings" => self.change(key, v),
            "diagnostics" => Ok(self.state().diagnostics()),
            "api-usage-editor" | "api-usage-save" | "api-usage-remove" => {
                if !self.state().instances.iter().any(|i| i["id"] == v["id"]) {
                    return Err("未找到该实例".into());
                }
                let mut api = self.api.lock().unwrap();
                let result = api.command(key, v)?;
                self.store_api(&api);
                drop(api);
                self.publish();
                Ok(result)
            }
            "release-history"
            | "open-release-history"
            | "reset-view"
            | "reset-refresh"
            | "reset-reminders"
            | "reset-source"
            | "reset-post"
            | "update-status"
            | "update-check"
            | "update-release" => Remote::execute(&self.remote, key, v, |r| self.drain_remote(r)),
            _ => Err("不支持此操作".into()),
        }
    }
    pub fn call(&self, method: &str, p: Value) -> Reply {
        if self.stopped() {
            return Err("应用正在关闭".into());
        }
        match method {
            "bootstrap" | "snapshot" => Ok(self.state().snapshot()),
            "pet-state" => Ok(self.state().pet()),
            "command" => self.command(text(&p["command"]), &p["value"]),
            "rows" => self.ledger.lock().unwrap().rows(&p["filter"]),
            "rebuild" if !self.fixture => self.scan(true),
            "import-settings" => self.change(method, &p["settings"]),
            "mode" => self.change(method, &p["mode"]),
            "add-home" if !self.fixture => {
                self.change(method, &p["path"])?;
                Ok(p["path"].clone())
            }
            "backup" if !self.fixture => {
                let path = Path::new(text(&p["path"]));
                if path.starts_with(&self.directory) {
                    return Err("请选择独立备份目录".into());
                }
                self.ledger.lock().unwrap().backup(path)?;
                Ok(json!(true))
            }
            "follow-offset" => self.change("follow-offset", &p),
            "dashboard-open" => {
                let mut r = self.remote.lock().unwrap();
                if self.state().prefs.settings["startupUpdateReminder"] == true {
                    r.dashboard_open();
                }
                self.drain_remote(&mut r);
                Ok(Value::Null)
            }
            "composer-status" if !self.fixture => {
                self.state().composer_status = p;
                self.publish();
                Ok(Value::Null)
            }
            "host" if !self.fixture => {
                let prefs = {
                    let mut s = self.state();
                    s.host = p.clone();
                    s.prefs.settings.clone()
                };
                // Switch the selected profile immediately on an ordinary window
                // change. A quota query in flight must never stall the UI.
                if let Ok(mut accounts) = self.accounts.try_lock() {
                    let items = accounts.discover(&prefs, &p);
                    let mut s = self.state();
                    if s.same_profiles(&prefs) && s.replace_instances(items) {
                        self.rescan.store(true, Ordering::Release);
                    }
                }
                self.publish();
                Ok(Value::Null)
            }
            _ => Err("不支持此操作".into()),
        }
    }
    fn dispatch(&self, app: &AppHandle, name: &str, payload: &Value) {
        match name {
            "menu" => {
                let state = payload.clone();
                let _ = app.run_on_main_thread(move || native::edit(|d| d.controls.update(&state)));
            }
            "pet-state" => {
                if self.sync_preferences {
                    let follow = payload
                        .pointer("/settings/mode")
                        .and_then(Value::as_str)
                        .map(|mode| mode == "follow");
                    let speech = payload
                        .pointer("/settings/speechEnabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let snap = payload
                        .pointer("/appearance/snapEnabled")
                        .and_then(Value::as_bool);
                    let _ = app.run_on_main_thread(move || {
                        native::edit(|d| {
                            d.speech = speech;
                            if let Some(enabled) = snap {
                                d.snap = enabled;
                            }
                            if let Some(mode) = follow {
                                d.apply_mode(mode);
                            }
                        })
                    });
                }
                let _ = app.emit_to("main", name, payload);
            }
            "notice" | "notice-relay" | "meal" | "task-runtime" | "expression" | "wait-sound" => {
                let _ = app.emit_to("main", name, payload);
            }
            "snapshot" | "reset" | "version" | "update-status" | "reset-state" | "update"
            | "release-history" => {
                let _ = app.emit_to("dashboard", name, payload);
            }
            _ => {}
        }
    }
}

fn focus_account(service: &Service, window: &WebviewWindow, id: &Value, completion: bool) -> Reply {
    let instance = {
        let s = service.state();
        if completion && (id != s.selected() || s.prefs.settings["mode"] != "follow") {
            return Ok(json!(false));
        }
        s.instances.iter().find(|i| i["id"] == *id).cloned()
    };
    let Some(instance) = instance else {
        return Ok(json!(false));
    };
    let (send, recv) = mpsc::channel();
    window
        .run_on_main_thread(move || {
            native::edit(|d| {
                let focused = if completion {
                    d.prefs.follow
                        && d.visible
                        && native::visible(d.pet)
                        && d.bound_home.as_deref() == instance["home"].as_str()
                        && d.follower.focus_completed(&instance)
                } else {
                    d.follower.focus(&instance)
                };
                let _ = send.send(focused);
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(json!(recv
        .recv_timeout(Duration::from_secs(3))
        .unwrap_or(false)))
}

#[tauri::command]
pub async fn backend(window: WebviewWindow, method: String, params: Option<Value>) -> Reply {
    let label = window.label().to_owned();
    let service = window.state::<Arc<Service>>().inner().clone();
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    let params = params.unwrap_or_else(|| json!({}));
    tauri::async_runtime::spawn_blocking(move || match (label.as_str(), method.as_str()) {
        ("main", "pet-state") => service.call("pet-state", json!({})),
        ("main", "update-shown") => {
            let shown = service.state().update_shown(text(&params["version"]));
            Ok(json!(shown))
        }
        ("main", "open-rust-release") => {
            crate::views::show_cached_update(&service.app);
            Ok(json!(true))
        }
        ("waits", "dismiss-wait") => {
            let id = params["id"].as_u64().ok_or("无效的待办编号")?;
            let removed = service.state().tasks.dismiss_wait(id);
            if removed {
                service.publish();
            }
            Ok(json!(removed))
        }
        ("main", "meal-shown") => service.meal_shown(&params["key"]),
        ("main", "focus-completed") if !service.fixture => {
            focus_account(&service, &window, &params["id"], true)
        }
        ("main", "open-announcement") if !service.fixture => {
            // Accept an ID only. Resolve it against the validated, current feed.
            let url = service.command("reset-post", &params["id"])?;
            let url = url
                .as_str()
                .filter(|u| u.starts_with("https://x.com/thsottiaux/status/"))
                .ok_or("公告已失效")?;
            dialogs::open_url(windows::Win32::Foundation::HWND(owner as _), url)?;
            Ok(json!(true))
        }
        ("dashboard", "bootstrap" | "snapshot") => service.call(&method, json!({})),
        ("dashboard", "take-menu-update") => Ok(json!(crate::views::take_update_request())),
        ("dashboard", "command") => {
            let key = params["command"].as_str().ok_or("无效操作")?;
            match key {
                "focus" if !service.fixture => {
                    focus_account(&service, &window, &params["value"], false)
                }
                "add-home" | "rebuild" | "backup" | "export-json" | "export-csv"
                | "import-settings" | "export-settings" | "diagnostics" => {
                    dialogs::file_action(owner, &service, key, &params["value"])
                }
                "release-history"
                | "open-release-history"
                | "reset-view"
                | "reset-refresh"
                | "reset-reminders"
                | "reset-source"
                | "reset-post"
                | "update-status"
                | "update-check"
                | "update-release"
                | "default-settings"
                | "startup-status"
                | "normalize-settings"
                | "select-character"
                | "dragon-equipment"
                | "snapshot"
                | "refresh"
                | "account-activity"
                | "report"
                | "settings"
                | "replace-settings"
                | "appearance"
                | "api-usage-editor"
                | "api-usage-save"
                | "api-usage-remove" => service.call("command", params),
                _ => Err("当前版本不支持此操作".into()),
            }
        }
        _ => Err("此窗口无权执行该操作".into()),
    })
    .await
    .map_err(|_| "本地请求失败".to_owned())?
}
