#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use dragon_girl_rust::{accounts, ledger, settings, storage};
mod api_usage;
mod backend;
mod bubble_input;
mod codex_state;
mod composer;
mod composer_usage;
mod composer_view;

mod dashboard_fit;
mod diagnostics;
mod dialogs;
mod follow;
mod geometry;
mod instance;
mod integration;
mod menu;
mod native;
mod remote;
mod rendering;
mod startup;
mod tasks;
mod updater;
mod vault;
mod views;
mod wait_view;
mod wave;

use follow::Follower;
use geometry::{Mask, Placement, Press, Screen};
use native::{position, rect, show, Surface};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use windows::Win32::{Foundation::HWND, UI::HiDpi::GetDpiForWindow};

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    position: Option<[i32; 2]>,
    placement: Option<Placement>,
    offset: [f64; 2],
    offset_migrated: bool,
    // Old prototypes persisted top=true even without an explicit opt-in.
    // Only a deliberate choice under the new desktop policy may override it.
    #[serde(rename = "desktop_topmost")]
    top: bool,
    follow: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            position: None,
            placement: None,
            offset: [1., 1.],
            offset_migrated: false,
            top: false,
            follow: true,
        }
    }
}

impl Prefs {
    fn remember(&mut self, screen: Screen, at: [i32; 2], size: [i32; 2]) {
        self.position = Some(at);
        self.placement = Some(screen.capture(at, size));
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        // The first prototype persisted its left-hand default even when
        // the user only toggled a menu option. Upgrade that preset once.
        let legacy = value.as_object()?.contains_key("pass");
        let mut prefs: Self = serde_json::from_value(value).ok()?;
        if legacy && prefs.offset == [0., 1.] {
            prefs.follow = true;
            prefs.offset = [1., 1.];
            prefs.position = None;
            prefs.placement = None;
        }
        Some(prefs)
    }
}

struct Desktop {
    app: tauri::AppHandle,
    pet: HWND,
    bubble: Option<HWND>,
    waits: wait_view::Inbox,
    composer: composer_view::Overlay,
    wave: Option<wave::Wave>,
    bubble_input: Option<bubble_input::BubbleInput>,
    bubble_idle: Option<Instant>,
    bubble_pending: bool,
    balloon: Option<views::Balloon>,
    work_area: Option<[i32; 4]>,
    current_screen: Option<Screen>,
    next_press_scan: Instant,
    cursor: Option<(i32, i32, bool)>,
    service: Arc<backend::Service>,
    bound_home: Option<String>,
    wake: Option<instance::Wake>,
    showing: Option<bool>,
    speech: bool,
    bubble_approach: views::Approach,
    next_desktop_scan: Instant,
    snap: bool,
    input: Surface,
    controls: menu::Controls,
    settings: PathBuf,
    prefs: Prefs,
    mask: Option<Mask>,
    visible: bool,
    follower: Follower,
    press: Option<Press>,
    log: diagnostics::Log,
    started: Instant,
}

impl Desktop {
    fn apply_binding(&mut self, binding: &serde_json::Value) {
        self.composer.enabled = binding["showComposerUsage"] == true && !self.service.fixture;
        self.follower
            .set_pinned(binding["pinned"].as_object().map(|_| &binding["pinned"]));
        let home = binding["home"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        if home != self.bound_home {
            self.cancel();
            self.bound_home = home;
        }
        let offset = &binding["offset"];
        if self.bound_home.is_some() && !self.prefs.offset_migrated {
            // Carry over the old global position once, without overriding an
            // imported position or reviving it after a settings reset.
            self.prefs.offset_migrated = true;
            if !offset.is_object() && self.prefs.offset != [1., 1.] {
                self.persist_offset();
                self.save();
                return;
            }
            self.save();
        }
        self.prefs.offset = [
            offset["x"].as_f64().unwrap_or(1.),
            offset["y"].as_f64().unwrap_or(1.),
        ];
        self.follower.set_offset(self.prefs.offset);
        self.refresh();
    }

    fn persist_offset(&self) {
        if let Some(home) = self.bound_home.as_ref() {
            self.service.notify(
                "follow-offset",
                json!({"home":home,"offset":self.prefs.offset}),
            );
        }
    }

    fn apply_mode(&mut self, follow: bool) {
        if self.prefs.follow == follow {
            return;
        }
        self.cancel();
        self.prefs.follow = follow;
        self.refresh();
        self.save();
    }

    fn save(&self) {
        if !self.service.fixture {
            if let Ok(bytes) = serde_json::to_vec_pretty(&self.prefs) {
                let tmp = self.settings.with_extension("tmp");
                if fs::write(&tmp, bytes).is_ok() {
                    let _ = fs::rename(tmp, &self.settings);
                }
            }
        }
    }

    fn action(&mut self, id: &str) {
        self.cancel();
        match id {
            "show" => self.visible = !self.visible,
            "top" if !self.prefs.follow => self.prefs.top = !self.prefs.top,
            "follow" => {
                self.prefs.follow = !self.prefs.follow;
                self.service.notify(
                    "mode",
                    json!({"mode":if self.prefs.follow {"follow"} else {"desktop"}}),
                );
            }
            "diagnostics" => self.log.toggle(),
            "reset" => {
                self.visible = true;
                if self.prefs.follow {
                    self.prefs.offset = [1., 1.];
                    self.follower.set_offset(self.prefs.offset);
                    self.persist_offset();
                } else {
                    self.prefs.position = None;
                    self.prefs.placement = None;
                    if let (Some(screen), Some(mask)) = (self.current_screen, &self.mask) {
                        let size = mask.size(screen.dpi);
                        self.prefs.remember(screen, screen.home(size), size);
                    }
                }
            }
            _ => return,
        }
        self.refresh();
        self.save();
    }

    fn cancel(&mut self) {
        if self.press.as_ref().is_some_and(|p| p.dragging) {
            let _ = self.app.emit_to("main", "pet-dragging", false);
        }
        if self.press.take().is_some() {
            self.gesture("cancel", [0, 0]);
        }
        self.interval();
    }

    fn interval(&mut self) {
        self.input.interval(if self.press.is_some() {
            10
        } else if self.visible && self.prefs.follow {
            if self.showing == Some(false) {
                200
            } else {
                32
            }
        } else if self.visible || self.log.enabled || self.mask.is_none() {
            64
        } else {
            1000
        });
    }

    fn gesture(&self, phase: &str, [x, y]: [i32; 2]) {
        if !self.log.testing() {
            let _ = self
                .app
                .emit_to("main", "pet-gesture", json!({"phase":phase,"x":x,"y":y}));
        }
    }

    fn pointer(&mut self, point: [i32; 2], down: bool) {
        if down {
            if !native::visible(self.input.hwnd) {
                return;
            }
            let Some([x, y, ..]) = rect(self.pet) else {
                return;
            };
            let dpi = unsafe { GetDpiForWindow(self.pet) }.max(96);
            self.warm_bubble();
            self.gesture(
                "press",
                [
                    (point[0] - x) * 96 / dpi as i32,
                    (point[1] - y) * 96 / dpi as i32,
                ],
            );
            self.press = Some(Press::new(point, [x, y], dpi));
            self.next_press_scan = Instant::now();
            self.interval();
        } else if self.press.is_some() {
            if !self.keep_pressed_host(true) {
                return;
            }
            self.drag(point);
            if self.press.take().is_some_and(|p| p.dragging) {
                self.gesture("cancel", [0, 0]);
                let _ = self.app.emit_to("main", "pet-dragging", false);
                if let (Some(frame), Some(screen)) = (rect(self.pet), Screen::near(point)) {
                    let frame @ [l, t, r, b] = screen.drop_frame(frame, self.snap);
                    if self.prefs.follow {
                        self.follower.set_offset_from_rect(frame);
                        self.prefs.offset = self.follower.offset();
                        self.persist_offset();
                    } else {
                        self.prefs.remember(screen, [l, t], [r - l, b - t]);
                    }
                    self.save();
                }
            } else {
                self.gesture("release", [0, 0]);
                let _ = self.app.emit_to("main", "pet-click", self.log.testing());
            }
            self.refresh();
        }
    }

    fn drag(&mut self, point: [i32; 2]) {
        let (Some(press), Some(mask), Some(screen)) =
            (&mut self.press, &self.mask, Screen::near(point))
        else {
            return;
        };
        let dragging = press.dragging;
        if let Some(at) = press.motion(point, screen.dpi) {
            let size = mask.size(screen.dpi);
            if !dragging {
                self.end_wave();
                let _ = self.app.emit_to("main", "pet-dragging", true);
            }
            // Leave the cursor on the grabbed pixel until release, even at a monitor seam.
            if position(self.pet, at, size) {
                self.current_screen = Some(screen);
                self.sync_input(screen);
                self.place_waits();
            }
        }
    }

    fn track_host(&mut self) -> Option<Screen> {
        let screen = self.follower.update(self.pet.0 as isize);
        if !self.service.fixture {
            if let Some(host) = self.follower.take_snapshot() {
                self.service.notify("host", host);
            }
            if let Some(status) = self.composer.sync(self.follower.composer_target()) {
                self.service.notify("composer-status", json!(status));
            }
        }
        screen
    }

    // A minimize, modal dialog, or change of Codex window can happen while
    // the mouse is down. Never apply the old gesture to the replacement host.
    fn keep_pressed_host(&mut self, releasing: bool) -> bool {
        if !self.prefs.follow || (!releasing && Instant::now() < self.next_press_scan) {
            return true;
        }
        self.next_press_scan = Instant::now() + Duration::from_millis(64);
        let before = self.follower.target().map(|h| h.0);
        if self.track_host().is_none() || self.follower.target().map(|h| h.0) != before {
            self.cancel();
            self.refresh();
            return false;
        }
        self.stack_with_wave();
        true
    }

    fn tick(&mut self) {
        if self.controls.tracking {
            return;
        }
        if self.wake.as_ref().is_some_and(instance::Wake::pending) {
            if !self.visible {
                self.action("show");
            }
            views::dashboard(&self.app, false);
        }
        if self.mask.is_none() {
            if self.started.elapsed() > Duration::from_secs(15) {
                self.log.error("WebView2 立绘初始化超时");
                self.app.exit(1);
            }
            return;
        }
        if self.press.is_some() {
            if !self.keep_pressed_host(false) {
                return;
            }
            // Only poll while pressed. A non-activating background window
            // cannot rely on mouse capture once outside the hit region.
            if let Some(point) = native::cursor() {
                if native::primary_pressed() {
                    self.drag(point);
                } else {
                    self.pointer(point, false);
                }
            } else {
                self.cancel();
            }
        } else {
            self.refresh();
        }
        self.diagnose();
        self.update_cursor();
    }

    fn sync_input(&mut self, screen: Screen) {
        if let Some(mask) = self.mask.as_ref() {
            let host = self.follower.target().filter(|_| self.prefs.follow);
            if let Err(error) = self.input.sync(self.pet, mask, host, screen) {
                show(self.input.hwnd, false);
                self.log.error(error);
            }
        }
    }

    fn sync_desktop_stack(&mut self, force: bool) {
        if self.prefs.follow || self.prefs.top {
            self.follower.clear_desktop_order();
            return;
        }
        self.follower.stack_desktop(
            [
                Some(self.pet),
                Some(self.input.hwnd),
                self.bubble,
                self.bubble_input.as_ref().map(|input| input.hwnd),
                self.waits.hwnd,
            ],
            force,
        );
    }

    fn refresh(&mut self) {
        self.interval();
        if self.press.is_some() || self.controls.tracking {
            return;
        }
        if self.mask.is_none() {
            return;
        }
        // A desktop instance only needs host discovery for account hints
        // and foreground changes. Follow mode also tracks actual movement.
        let scan = self.prefs.follow
            || self.composer.active()
            || self.wave.is_some()
            || Instant::now() >= self.next_desktop_scan
            || self.follower.foreground_changed();
        let host_screen = if scan {
            self.next_desktop_scan = Instant::now() + Duration::from_secs(2);
            self.track_host()
        } else {
            None
        };
        if !self.visible || (self.prefs.follow && host_screen.is_none()) {
            show(self.input.hwnd, false);
            show(self.pet, false);
            self.end_wave();
            self.pet_visibility(false);
            self.place_bubble(false);
            self.place_waits();
            self.sync_desktop_stack(false);
            return;
        }
        let screen = if self.prefs.follow {
            host_screen
        } else {
            let origin = self
                .prefs
                .placement
                .map(|p| p.origin)
                .or(self.prefs.position)
                .unwrap_or([0, 0]);
            Screen::near(origin)
        };
        let (Some(screen), Some(mask)) = (screen, &self.mask) else {
            return;
        };
        let size = mask.size(screen.dpi);
        let at = if self.prefs.follow {
            let Some(at) = self.follower.place_sized(size, screen.area) else {
                return;
            };
            at
        } else if let Some(placement) = self.prefs.placement {
            screen.restore(placement, size)
        } else {
            let at = self
                .prefs
                .position
                .map_or_else(|| screen.home(size), |p| screen.fit(p, size));
            self.prefs.remember(screen, at, size);
            at
        };
        if !position(self.pet, at, size) {
            return;
        }
        self.current_screen = Some(screen);
        let area @ [x, y, width, height] = screen.relative_work_area(at);
        if self.work_area != Some(area) {
            self.work_area = Some(area);
            let _ = self.app.emit_to(
                "main",
                "pet-work-area",
                json!({
                    "x":x, "y":y, "width":width, "height":height,
                }),
            );
        }
        if !self.prefs.follow {
            self.prefs.position = Some(at);
            if self.prefs.top {
                native::topmost(self.pet, true);
            }
        }
        let newly_shown = self.showing != Some(true);
        show(self.pet, true);
        self.pet_visibility(true);
        self.sync_desktop_stack(newly_shown);
        self.stack_with_wave();
        self.sync_input(screen);
        self.place_bubble(false);
        self.place_waits();
    }
}

#[tauri::command]
fn feedback_shown(app: tauri::AppHandle) {
    let _ = app.run_on_main_thread(|| native::edit(|d| d.log.feedback_count += 1));
}

#[tauri::command]
fn ready(
    window: tauri::WebviewWindow,
    width: i32,
    height: i32,
    mask: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    let mask = Mask::parse(width, height, &mask)?;
    window
        .run_on_main_thread(move || {
            native::edit(|d| {
                let resized = d
                    .mask
                    .as_ref()
                    .is_some_and(|old| old.width != mask.width || old.height != mask.height);
                if resized {
                    d.cancel();
                    if !d.prefs.follow {
                        if let Some(frame @ [l, t, r, b]) = rect(d.pet) {
                            if let Some(screen) = Screen::near([(l + r) / 2, (t + b) / 2]) {
                                let size = mask.size(screen.dpi);
                                d.prefs.remember(screen, screen.resize(frame, size), size);
                                d.save();
                            }
                        }
                    }
                }
                d.mask = Some(mask);
                d.work_area = None;
                d.input.invalidate();
                d.refresh();
            })
        })
        .map_err(|e| e.to_string())
}

fn main() {
    if composer::run_sampler() {
        return;
    }
    if startup::headless() {
        return;
    }
    if let Err(message) = rendering::wait_for_restart() {
        dialogs::startup_error(message);
        return;
    }
    let fixture = std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--integration-test" | "--self-test" | "--sample" | "--demo"
        )
    });
    let integration = std::env::args().any(|a| a == "--integration-test");
    tauri::Builder::default()
        .manage(views::BubbleState::default())
        .manage(updater::ProgressState::default())
        .invoke_handler(tauri::generate_handler![
            ready,
            feedback_shown,
            rendering::render_status,
            rendering::restart_pet,
            updater::install_rust_update,
            updater::rust_update_progress,
            backend::backend,
            views::desktop,
            views::bubble,
            views::bubble_ready,
            wait_view::wait_panel,
            wave::prayer_wave,
            wave::wave_ready,
            wave::wave_finished,
            integration::check_view
        ])
        .on_window_event(|window, event| {
            if window.label() == "dashboard"
                && matches!(
                    event,
                    tauri::WindowEvent::Moved(_)
                        | tauri::WindowEvent::Resized(_)
                        | tauri::WindowEvent::ScaleFactorChanged { .. }
                )
            {
                dashboard_fit::schedule(window.app_handle());
            }
            if window.label() == "dashboard" && matches!(event, tauri::WindowEvent::Destroyed) {
                views::take_update_request();
                window
                    .state::<Arc<backend::Service>>()
                    .notify("command", json!({"command":"reset-view","value":false}));
            }
        })
        .setup(move |app| {
            let mut dir = app.path().app_local_data_dir()?;
            // Keep fixture logs out of the active desktop profile. Normal
            // launches must always use the application's own data directory.
            if fixture {
                if let Some(test) = std::env::var_os("DRAGON_RUST_TEST_DIR")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                {
                    dir = test;
                }
            }
            fs::create_dir_all(&dir)?;
            let wake = if fixture {
                None
            } else {
                Some(instance::Wake::new()?)
            };
            let settings = dir.join("prototype.json");
            let prefs = if fixture {
                Prefs {
                    // The hidden offline interaction fixture needs an unobscured
                    // hit target. Normal runs and the stack probe use user policy.
                    top: integration,
                    follow: !integration,
                    ..Prefs::default()
                }
            } else {
                if updater::installing(&dir) {
                    app.handle().exit(0);
                    return Ok(());
                }
                let Some(lock) = startup::desktop_lock(&dir)? else {
                    if let Some(wake) = &wake {
                        if startup::reason() == "manual"
                            && !std::env::args()
                                .any(|s| matches!(s.as_str(), "--startup" | "--autostart"))
                        {
                            wake.signal()?;
                        }
                    }
                    app.handle().exit(0);
                    return Ok(());
                };
                let prefs = match storage::snapshot_preferences(&dir)
                    .and_then(|()| storage::load_preferences(&settings, Prefs::decode))
                {
                    Ok(prefs) => prefs,
                    Err(message) => {
                        dialogs::startup_error(&message);
                        app.handle().exit(1);
                        return Ok(());
                    }
                };
                if !startup::allowed(&dir) {
                    app.handle().exit(0);
                    return Ok(());
                }
                app.manage(lock);
                updater::clean_downloads(&dir);
                prefs
            };
            // WebView2 picks its browser flags at creation. Choose them once,
            // after the instance lock, before any window can create a browser.
            let window = rendering::open_main(app.handle(), &dir, fixture)?;
            window.set_ignore_cursor_events(true)?;
            let pet = window.hwnd()?;
            let service = match backend::Service::start(app.handle().clone(), &dir, fixture) {
                Ok(service) => service,
                Err(message) => {
                    if !fixture {
                        dialogs::startup_error(&message);
                    }
                    app.handle().exit(1);
                    return Ok(());
                }
            };
            app.manage(service.clone());
            let log = diagnostics::Log::new(&dir);
            let controls = menu::Controls::new(app)?;
            let mut follower = Follower::default();
            follower.set_offset(prefs.offset);
            let mut input = Surface::new(pet)?;
            input.interval(100);
            native::install(Desktop {
                app: app.handle().clone(),
                pet,
                bubble: None,
                waits: Default::default(),
                composer: Default::default(),
                wave: None,
                bubble_input: None,
                bubble_idle: None,
                bubble_pending: false,
                balloon: None,
                work_area: None,
                current_screen: None,
                next_press_scan: Instant::now(),
                cursor: None,
                service,
                bound_home: None,
                wake,
                showing: None,
                speech: true,
                bubble_approach: views::Approach::default(),
                next_desktop_scan: Instant::now(),
                snap: true,
                input,
                controls,
                settings,
                prefs,
                mask: None,
                visible: true,
                follower,
                press: None,
                log,
                started: Instant::now(),
            });
            if integration {
                integration::start(app.handle().clone(), &dir);
            } else if std::env::args().any(|s| s == "--sample")
                && std::env::args().any(|s| s == "--animate")
            {
                integration::animate_sample(app.handle().clone(), &dir);
            } else if startup::reason() == "manual"
                && std::env::args().any(|s| s == "--dashboard" || s == "--demo")
            {
                views::dashboard(app.handle(), false);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("无法启动大肥龙 Rust")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                native::edit(|d| d.composer = Default::default());
                if let Some(service) = app.try_state::<Arc<backend::Service>>() {
                    service.shutdown();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_preferences_preserve_bad_bytes_and_propagate_read_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prototype.json");
        let load = || storage::load_preferences(&path, Prefs::decode);
        assert!(load().unwrap().follow);
        fs::create_dir(&path).unwrap();
        assert!(load().is_err());
        fs::remove_dir(&path).unwrap();
        let bad = br#"{"position":"invalid","desktop_topmost":true}"#;
        fs::write(&path, bad).unwrap();
        assert!(load().unwrap().follow);
        assert_eq!(fs::read(&path).unwrap(), bad);
        fs::write(&path, br#"{"position":[64,125],"desktop_topmost":true}"#).unwrap();
        let prefs = load().unwrap();
        assert!(prefs.top);
        assert_eq!(prefs.position, Some([64, 125]));
        let copy = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|p| p != &path)
            .unwrap();
        assert_eq!(fs::read(copy).unwrap(), bad);
    }

    #[test]
    fn legacy_top_does_not_override_desktop_stacking_or_change_placement() {
        assert!(Prefs::default().follow);
        assert!(!Prefs::default().top);
        let mut prefs =
            Prefs::decode(br#"{"position":[1710,900],"top":true,"follow":false}"#).unwrap();
        assert!(!prefs.top && !prefs.follow);
        assert_eq!(prefs.position, Some([1710, 900]));
        assert!(prefs.placement.is_none());
        let screen = Screen {
            area: [0, 0, 1920, 1080],
            dpi: 96,
        };
        prefs.remember(screen, [1710, 900], [210, 180]);
        let loaded = Prefs::decode(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(
            screen.restore(loaded.placement.unwrap(), [260, 231]),
            [1660, 849]
        );
    }

    #[test]
    fn deliberate_desktop_pin_round_trips_separately_from_legacy_top() {
        let mut prefs = Prefs::decode(br#"{"top":true,"follow":false}"#).unwrap();
        assert!(!prefs.top);
        prefs.top = true;
        let saved = serde_json::to_vec(&prefs).unwrap();
        let loaded = Prefs::decode(&saved).unwrap();
        assert!(loaded.top && !loaded.follow);
        assert!(serde_json::to_value(&loaded).unwrap().get("top").is_none());
    }

    #[test]
    fn migrate_legacy_startup_then_respect_manual_choices() {
        let mut prefs = Prefs::decode(
            br#"{"position":[24,1145],"offset":[0,1],"top":false,"follow":false,"pass":true}"#,
        )
        .unwrap();
        assert!(prefs.follow);
        assert_eq!(prefs.offset, [1., 1.]);
        assert_eq!(prefs.position, None);
        assert!(!prefs.top);
        prefs.follow = false;
        prefs.offset = [0., 1.];
        let saved = serde_json::to_vec(&prefs).unwrap();
        let loaded = Prefs::decode(&saved).unwrap();
        assert!(!loaded.follow);
        assert_eq!(loaded.offset, [0., 1.]);
    }
}
