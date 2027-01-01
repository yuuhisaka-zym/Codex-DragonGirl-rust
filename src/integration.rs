//! End-to-end offline test of the packaged WebView2 -> Rust pipeline.
//! Only enabled by --integration-test or --sample --animate. No real accounts or physical input.
use crate::{backend::Service, native, views};
use serde_json::{json, Value};
use std::sync::{atomic::AtomicU8, mpsc};
use std::{
    fs,
    path::Path,
    sync::{atomic::Ordering, Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

static OPENED: AtomicU8 = AtomicU8::new(0);
const MENU_TIMER: usize = 3;
enum MenuStep {
    Root,
    Expand(HWND),
    HoverSize(HWND),
    ChooseSize(HWND),
    Collapse(HWND),
    Dismiss(HWND),
    Failed,
}

struct MenuProbe {
    native: HMENU,
    tray: bool,
    step: MenuStep,
    deadline: std::time::Instant,
}

thread_local! {
    static TRACKED: std::cell::Cell<Option<MenuProbe>> = const {std::cell::Cell::new(None)};
}

// Enumerate only the fixture's GUI thread. The user may have another copy
// running with the same window class and title.
fn menu_windows(input: HWND) -> Vec<HWND> {
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> windows::core::BOOL {
        let mut name = [0u16; 64];
        let len = GetClassNameW(window, &mut name);
        if native::visible(window)
            && name[..len as usize]
                .iter()
                .copied()
                .eq("DragonGirlRustMenu".encode_utf16())
        {
            // EnumThreadWindows calls this synchronously with our own Vec.
            (*(data.0 as *mut Vec<HWND>)).push(window);
        }
        true.into()
    }
    let mut panels = Vec::<HWND>::new();
    unsafe {
        let thread = GetWindowThreadProcessId(input, None);
        let _ = EnumThreadWindows(
            thread,
            Some(collect),
            LPARAM((&mut panels as *mut Vec<HWND>) as isize),
        );
    }
    panels
}

fn menu_size(window: HWND, width: Option<i32>, height: i32) -> bool {
    let dpi = unsafe { GetDpiForWindow(window) } as i32;
    let pixels = |logical: i32| (logical * dpi + 48) / 96;
    // Border and row positions can be independently rounded at fractional DPI.
    dpi > 0
        && native::rect(window).is_some_and(|[x, y, r, b]| {
            width.is_none_or(|w| (r - x).abs_diff(pixels(w)) <= 3)
                && (b - y).abs_diff(pixels(height)) <= 3
        })
}

fn menu_keys(
    root: HWND,
    keys: &[windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY],
) -> bool {
    keys.iter().all(|vk| unsafe {
        PostMessageW(Some(root), WM_KEYDOWN, WPARAM(vk.0 as usize), LPARAM(1)).is_ok()
    })
}

// Simulate input only on the popup owned by this test instance. Do not
// move the desktop pointer or use global mouse/keyboard injection.
fn menu_pointer(hwnd: HWND, message: u32, x: i32, y: i32) -> bool {
    let dpi = unsafe { GetDpiForWindow(hwnd) } as i32;
    let px = |n: i32| (n * dpi + 48) / 96;
    let at = LPARAM((px(x) | (px(y) << 16)) as isize);
    unsafe {
        PostMessageW(
            Some(hwnd),
            message,
            WPARAM(usize::from(message == WM_LBUTTONDOWN)),
            at,
        )
        .is_ok()
    }
}

unsafe extern "system" fn probe_menu(input: HWND, _: u32, _: usize, _: u32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_DOWN, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RIGHT,
    };
    let Some(mut probe) = TRACKED.take() else {
        return;
    };
    let panels = menu_windows(input);
    if panels.is_empty() && GetMenuItemRect(None, probe.native, 1, &mut RECT::default()).is_ok() {
        // Never leave a fallback TrackPopupMenu running or count it as a
        // successful test of the custom surface.
        let _ = EndMenu();
        probe.step = MenuStep::Failed;
    } else if std::time::Instant::now() >= probe.deadline {
        probe.step = MenuStep::Failed;
        for hwnd in panels {
            let _ = PostMessageW(Some(hwnd), WM_CANCELMODE, WPARAM(0), LPARAM(0));
            menu_keys(hwnd, &[VK_ESCAPE, VK_ESCAPE]);
        }
        let _ = EndMenu();
    } else {
        match probe.step {
            MenuStep::Root if panels.len() == 1 => {
                let root = panels[0];
                // Home skips the disabled title. Five down keys skip the separator and reach Actions.
                if probe.tray
                    && menu_size(root, Some(275), 426)
                    && menu_pointer(root, WM_MOUSEMOVE, 100, 255)
                {
                    probe.step = MenuStep::HoverSize(root);
                } else if menu_size(root, Some(275), 426)
                    && menu_keys(
                        root,
                        &[
                            VK_HOME, VK_DOWN, VK_DOWN, VK_DOWN, VK_DOWN, VK_DOWN, VK_RIGHT,
                        ],
                    )
                {
                    probe.step = MenuStep::Expand(root);
                }
            }
            MenuStep::HoverSize(root) if panels.len() == 2 && panels.contains(&root) => {
                if let Some(child) = panels
                    .into_iter()
                    .find(|&h| h != root && menu_size(h, Some(200), 224))
                {
                    if menu_pointer(child, WM_LBUTTONDOWN, 66, 70)
                        && menu_pointer(child, WM_LBUTTONUP, 66, 70)
                    {
                        probe.step = MenuStep::ChooseSize(root);
                    }
                }
            }
            MenuStep::Expand(root)
                if panels.len() == 2
                    && panels.contains(&root)
                    && panels
                        .iter()
                        .any(|&hwnd| hwnd != root && menu_size(hwnd, None, 252))
                    && menu_keys(root, &[VK_LEFT]) =>
            {
                probe.step = MenuStep::Collapse(root);
            }
            MenuStep::Collapse(root) if panels == [root] && menu_keys(root, &[VK_ESCAPE]) => {
                probe.step = MenuStep::Dismiss(root);
            }
            _ => {}
        }
    }
    TRACKED.set(Some(probe));
}

pub fn observe_menu(d: &crate::Desktop, menu: HMENU, tray: bool) -> Option<bool> {
    if !active(&d.app) {
        return Some(false);
    }
    if unsafe { SetTimer(Some(d.input.hwnd), MENU_TIMER, 105, Some(probe_menu)) } == 0 {
        return None;
    }
    TRACKED.set(Some(MenuProbe {
        native: menu,
        tray,
        step: MenuStep::Root,
        deadline: std::time::Instant::now() + Duration::from_millis(1800),
    }));
    Some(true)
}

pub fn finish_menu(input: HWND, command: Option<u32>) {
    if let Some(probe) = TRACKED.take() {
        unsafe {
            let _ = KillTimer(Some(input), MENU_TIMER);
        }
        let root = match probe.step {
            MenuStep::Dismiss(root) if !probe.tray && command == Some(0) => root,
            MenuStep::ChooseSize(root) if probe.tray && command == Some(crate::menu::SIZE + 1) => {
                root
            }
            _ => return,
        };
        if !native::visible(root) && menu_windows(input).is_empty() {
            OPENED.fetch_or(if probe.tray { 2 } else { 1 }, Ordering::Release);
        }
    }
}

fn on_ui<T: Send + 'static>(
    app: &AppHandle,
    check: impl FnOnce(&mut crate::Desktop) -> T + Send + 'static,
) -> Option<T> {
    let (send, recv) = mpsc::channel();
    app.run_on_main_thread(move || {
        native::edit(|d| {
            let _ = send.send(check(d));
        })
    })
    .ok()?;
    recv.recv_timeout(Duration::from_secs(2)).ok()
}

// Send messages only to this test instance. Check the real Windows hit target
// instead of invoking the JavaScript click handler directly.
fn bubble_message(app: &AppHandle, kind: &'static str, wheel: bool) -> bool {
    for _ in 0..45 {
        thread::sleep(Duration::from_millis(35));
        let sent = on_ui(app, move |d| {
            let input = d.bubble_input.as_ref()?.hwnd;
            if kind == "hidden" {
                return (d.balloon.is_none() && !native::visible(input)).then_some(true);
            }
            let model = d.balloon.as_ref()?;
            if model.content["kind"] != kind || !native::visible(input) {
                return None;
            }
            let [l, t, r, b] = native::rect(input)?;
            let x = (r - l) / 2;
            let y = (b - t) * 89 / 204;
            let at = |x, y| unsafe {
                WindowFromPoint(windows::Win32::Foundation::POINT { x: l + x, y: t + y })
            };
            if at(x, y) != input {
                return None;
            }
            if at(1, 1) == input || at(x, (b - t) * 191 / 204) == input {
                return Some(false);
            }
            let pos = LPARAM((x | (y << 16)) as isize);
            unsafe {
                if wheel {
                    PostMessageW(
                        Some(input),
                        WM_MOUSEWHEEL,
                        WPARAM(((-120i16) as u16 as usize) << 16),
                        pos,
                    )
                    .ok()?;
                } else {
                    PostMessageW(Some(input), WM_LBUTTONDOWN, WPARAM(1), pos).ok()?;
                    PostMessageW(Some(input), WM_LBUTTONUP, WPARAM(0), pos).ok()?;
                }
            }
            Some(true)
        });
        if let Some(Some(ok)) = sent {
            return ok;
        }
    }
    false
}

// Exercise the character path separately from clicks on the bubble itself.
fn check_tap_cycle(app: &AppHandle) -> bool {
    let Some(page) = app.get_webview_window("main") else {
        return false;
    };
    for expected in ["usage", "speech"] {
        let _ = app.emit_to("main", "pet-click", false);
        if !(0..45).any(|_| {
            thread::sleep(Duration::from_millis(35));
            on_ui(app, move |d| {
                d.balloon
                    .as_ref()
                    .is_some_and(|b| b.content["kind"] == expected)
            }) == Some(true)
        }) {
            return false;
        }
    }
    let _ = app.emit_to("main", "pet-click", false);
    if !bubble_message(app, "hidden", false) {
        return false;
    }
    for _ in 0..25 {
        let _ = page.eval(
            r##"if (document.getElementById('character').dataset.expression === 'grin' &&
                !document.getElementById('dragon-expression').hidden) {
                window.__TAURI__.core.invoke('check_view', {report:{grin:true}});
            }"##,
        );
        thread::sleep(Duration::from_millis(40));
        if app
            .state::<Report>()
            .0
            .lock()
            .unwrap()
            .get("main")
            .is_some_and(|report| report["grin"] == true)
        {
            return true;
        }
    }
    false
}

// The fixture starts pinned so input probes work even behind other apps.
// Turn it off with a real bubble visible and verify both WebViews AND both
// hit surfaces. The foreground window is sampled, never activated or moved.
fn check_desktop_stack(app: &AppHandle) -> Value {
    on_ui(app, |d| {
        let layers = [
            d.pet,
            d.input.hwnd,
            d.bubble?,
            d.bubble_input.as_ref()?.hwnd,
        ];
        if d.prefs.follow || !d.prefs.top || !layers.into_iter().all(native::visible) {
            return None;
        }
        d.action("top");
        let sample = (|| {
            let front = unsafe { GetForegroundWindow() };
            let order = crate::follow::visible_windows()?;
            let rank = |hwnd| order.iter().position(|&h| h == hwnd);
            let indices = layers.map(rank);
            let normal = layers.into_iter().all(|hwnd| unsafe {
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0
            });
            let ordered =
                indices.iter().all(Option::is_some) && indices.windows(2).all(|w| w[0] > w[1]);
            let above = d.follower.desktop_policy(front);
            let front_rank = rank(front);
            let correct_side = above.is_none_or(|raise| {
                front_rank.is_some() && indices.iter().all(|&pos| (pos < front_rank) == raise)
            });
            let no_focus = !layers.contains(&front) && unsafe { GetForegroundWindow() } == front;
            Some(json!({"ok":normal && ordered && correct_side && no_focus,
                "allNormal":normal,"layerOrder":indices,"foregroundRank":front_rank,
                "raise":above,"noActivate":no_focus}))
        })();
        d.action("top");
        sample
    })
    .flatten()
    .unwrap_or_else(|| json!({"ok":false}))
}

fn check_bubble_input(app: &AppHandle) -> Value {
    let service = app.state::<Arc<Service>>();
    let Ok(mut snapshot) = service.call("snapshot", json!({})) else {
        return json!({"ok":false});
    };
    snapshot["settings"]["soundEnabled"] = json!(false);
    let _ = service.call(
        "command",
        json!({"command":"settings","value":snapshot["settings"]}),
    );
    let failure = |step: &str| json!({"ok":false,"step":step});
    if !bubble_message(app, "speech", false) || !bubble_message(app, "hidden", false) {
        return failure("dismiss");
    }
    if !check_tap_cycle(app) {
        return failure("tap-cycle");
    }
    for kind in ["usage", "task-time"] {
        if kind == "task-time" {
            let _ = app.emit_to(
                "main",
                "task-runtime",
                json!({"active":true,"taskTime":"测试计时","poseSeq":0,"prayer":false}),
            );
        }
        let _ = app.emit_to("main", "pet-click", false);
        if !bubble_message(app, kind, false)
            || !bubble_message(app, "speech", false)
            || !bubble_message(app, "hidden", false)
        {
            return failure(kind);
        }
    }
    let _ = app.emit_to(
        "main",
        "notice",
        json!({"text":"长内容滚轮测试\n".repeat(18)}),
    );
    thread::sleep(Duration::from_millis(220));
    if !bubble_message(app, "notice", true) {
        return failure("wheel-target");
    }
    let Some(page) = app.get_webview_window("bubble") else {
        return failure("page");
    };
    let _=page.eval(r##"setTimeout(()=>window.__TAURI__.core.invoke("check_view",{report:{scrolled:document.querySelector("#bubble-content").scrollTop>0}}),200)"##);
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(40));
        if app
            .state::<Report>()
            .0
            .lock()
            .unwrap()
            .get("bubble")
            .is_some_and(|r| r["scrolled"] == true)
        {
            if !bubble_message(app, "notice", false) || !bubble_message(app, "hidden", false) {
                return failure("close-notice");
            }
            // Route a synthetic stable release through the actual policy and
            // minute-snapshot path. Never contact GitHub in this fixture.
            let mut prefs = snapshot["settings"].clone();
            prefs["quietStart"] = json!("00:00");
            prefs["quietEnd"] = json!("00:00");
            let save = |value: &Value| {
                service.call("command", json!({"command":"settings","value":value}))
            };
            if save(&prefs).is_err() {
                return failure("start-quiet");
            }
            service.seed_update_fixture();
            let quiet = service.call("pet-state", json!({})).unwrap_or_default();
            if quiet["quiet"] != true || !quiet["updateVersion"].is_null() {
                return failure("quiet-update");
            }
            if save(&snapshot["settings"]).is_err() {
                return failure("end-quiet");
            }
            if !(0..45).any(|_| {
                thread::sleep(Duration::from_millis(35));
                on_ui(app, |d| {
                    d.balloon
                        .as_ref()
                        .is_some_and(|b| b.content["text"] == "叮~叮！有新版本哟！")
                }) == Some(true)
            }) || !bubble_message(app, "notice", false)
                || !bubble_message(app, "hidden", false)
            {
                return failure("startup-update");
            }
            let Some(dashboard) = app.get_webview_window("dashboard") else {
                return failure("update-dashboard");
            };
            // A fresh check in this fixture would report an offline error.
            let cached = (0..50).any(|_| {
                let _ = dashboard.eval(r##"
                if (document.querySelector('#app-update-dialog').open &&
                    document.querySelector('#update-next').textContent === 'v9.8.7' &&
                    document.querySelector('#update-notes').textContent.includes('Offline update fixture') &&
                    document.querySelector('#update-status').dataset.error === 'false' &&
                    document.querySelector('#update-primary').textContent === '一键更新' &&
                    !document.querySelector('#update-primary').disabled &&
                    document.querySelector('#update-message').textContent.includes('个人设置')) {
                    document.querySelector('#update-close').click();
                    window.__TAURI__.core.invoke('check_view',{report:{cachedUpdate:true}});
                }"##);
                thread::sleep(Duration::from_millis(40));
                app.state::<Report>().0.lock().unwrap().get("dashboard")
                    .is_some_and(|v| v["cachedUpdate"] == true)
            });
            if !cached {
                return failure("cached-release");
            }
            service.seed_update_fixture();
            if !service
                .call("pet-state", json!({}))
                .is_ok_and(|v| v["updateVersion"].is_null())
            {
                return failure("repeated-update");
            }
            return json!({"ok":true,"usage":true,"taskTime":true,"grin":true,"dismiss":true,"scroll":true,"transparentCorners":true,"startupUpdate":true,"quietUpdate":true,"cachedUpdate":true});
        }
    }
    failure("scroll")
}

fn exercise_popups(app: &AppHandle) -> u8 {
    OPENED.store(0, Ordering::Release);
    for tray in [false, true] {
        let Some(true) = on_ui(app, move |d| {
            let Some([l, t, r, b]) = native::rect(d.input.hwnd) else {
                return false;
            };
            if tray {
                crate::menu::post_tray(d.input.hwnd, [r - 4, b - 4]);
            } else {
                let pos = LPARAM((((b - t) / 2) << 16 | ((r - l) / 2)) as isize);
                unsafe {
                    let _ = PostMessageW(Some(d.input.hwnd), WM_RBUTTONUP, WPARAM(0), pos);
                }
            }
            true
        }) else {
            return 0;
        };
        for _ in 0..85 {
            if OPENED.load(Ordering::Acquire) & if tray { 2 } else { 1 } != 0 {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
    }
    OPENED.load(Ordering::Acquire)
}

fn check_menus(app: &AppHandle) -> Value {
    let flags = exercise_popups(app);
    let mut applied = vec![];
    for (i, (_, percent)) in crate::menu::SIZES.into_iter().enumerate() {
        if on_ui(app, move |d| d.select_menu(crate::menu::SIZE + i as u32)).is_none() {
            break;
        }
        let mut confirmed = false;
        for _ in 0..45 {
            thread::sleep(Duration::from_millis(35));
            if on_ui(app, move |d| {
                let Some(mask) = d.mask.as_ref() else {
                    return false;
                };
                let Some(frame @ [l, t, r, b]) = native::rect(d.pet) else {
                    return false;
                };
                let dpi = unsafe { GetDpiForWindow(d.pet) };
                let Some(screen) = crate::geometry::Screen::near([l, t]) else {
                    return false;
                };
                let expected = (260 * percent + 50) / 100;
                let scale = if percent < 100 {
                    0.6 + 0.004 * percent as f64
                } else {
                    percent as f64 / 100.
                };
                // Original placeBubble offsets for a bottom-right pet in each menu size.
                let [dx, dy] = [
                    [177, 126],
                    [184, 131],
                    [198, 141],
                    [219, 156],
                    [275, 195],
                    [329, 234],
                ][i];
                let px = |n: i32| (n * screen.dpi as i32 + 48) / 96;
                let bubble_ready =
                    d.bubble
                        .and_then(native::rect)
                        .is_some_and(|[x, y, right, bottom]| {
                            (l - x).abs_diff(px(dx)) <= 1
                                && (t - y).abs_diff(px(dy)) <= 1
                                && right - x == px((242. * scale).round() as i32)
                                && bottom - y == px((204. * scale).round() as i32)
                        })
                        && d.balloon.as_ref().is_some_and(|model| {
                            model.content["side"] == "above"
                                && model.content["horizontal"] == "left"
                                && model.content["scale"]
                                    .as_f64()
                                    .is_some_and(|s| (scale - s).abs() < 0.001)
                        });
                mask.width == expected as i32
                    && [r - l, b - t] == mask.size(dpi)
                    && native::rect(d.input.hwnd) == Some(frame)
                    && [r, b] == [screen.area[2], screen.area[3]]
                    && d.input.guard > 0
                    && (d.controls.scale * 100. - percent as f64).abs() < 0.001
                    && bubble_ready
            }) == Some(true)
            {
                confirmed = true;
                break;
            }
        }
        if !confirmed {
            break;
        }
        applied.push(percent);
    }
    let checked = check_version_menu(app);
    json!({"ok":flags==3 && applied.len()==6 && checked, "petPopup":flags&1!=0,"trayPopup":flags&2!=0,"submenuNavigation":flags==3,"sizes":applied,"versionCheck":checked})
}

// The smoke test left the dashboard on Settings. Reusing it must route to
// the changelog again and report the offline fixture's actual check result.
fn check_version_menu(app: &AppHandle) -> bool {
    let Some(page) = app.get_webview_window("dashboard") else {
        return false;
    };
    if on_ui(app, |d| d.select_menu(crate::menu::CHECK_RUST_RELEASE)).is_none() {
        return false;
    }
    for _ in 0..50 {
        let _ = page.eval(
            r##"if (!document.getElementById('changelog').hidden &&
            document.getElementById('check-rust-release').textContent === '重新检查' &&
            document.getElementById('toast').textContent.includes('GitHub')) {
            window.__TAURI__.core.invoke('check_view', {report:{versionCheck:true}});
        }"##,
        );
        thread::sleep(Duration::from_millis(50));
        if app
            .state::<Report>()
            .0
            .lock()
            .unwrap()
            .get("dashboard")
            .is_some_and(|report| report["versionCheck"] == true)
        {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct Report(Mutex<serde_json::Map<String, Value>>);

pub fn active(app: &AppHandle) -> bool {
    app.try_state::<Report>().is_some()
}

#[tauri::command]
pub fn check_view(window: WebviewWindow, report: Value) {
    if let Some(state) = window.try_state::<Report>() {
        state
            .0
            .lock()
            .unwrap()
            .insert(window.label().to_owned(), report);
    }
}

// Sample the actual CSS transform in the packaged WebView. Status flags alone
// cannot tell if a down/up pair arrived before the first spring frame.
fn press_check(app: &AppHandle) -> Value {
    let Some(page) = app.get_webview_window("main") else {
        return Value::Null;
    };
    let service = app.state::<Arc<Service>>();
    let _ = service.call(
        "command",
        json!({"command":"appearance","value":{"scale":0.6}}),
    );
    let result = |name: &str| {
        app.state::<Report>()
            .0
            .lock()
            .unwrap()
            .get("main")
            .and_then(|r| r.get(name))
            .cloned()
    };
    let wait = |name: &str| {
        for _ in 0..100 {
            if let Some(value) = result(name) {
                return Some(value);
            }
            thread::sleep(Duration::from_millis(20));
        }
        None
    };
    let _ = page.eval(include_str!("../tests/press-feedback.js"));
    if wait("armed") != Some(json!(true)) {
        return json!({"ok":false,"step":"arm"});
    }
    let pressed = on_ui(app, |d| {
        let Some([l, t, r, b]) = native::rect(d.pet) else {
            return false;
        };
        let at = [(l + r) / 2, (t + b) / 2];
        d.pointer(at, true);
        d.pointer(at, false);
        true
    });
    if pressed != Some(true) {
        return json!({"ok":false,"step":"tap"});
    }
    let Some(tap) = wait("tap") else {
        return json!({"ok":false,"step":"tap-frame"});
    };
    // Send only the gesture edges for a sustained press so this test never
    // needs to hold down the user's physical mouse button.
    on_ui(app, |d| d.gesture("press", [78, 69]));
    let held = wait("held").unwrap_or_default();
    on_ui(app, |d| d.gesture("release", [0, 0]));
    let released = wait("released").unwrap_or_default();
    let ok = tap.as_f64().is_some_and(|s| s < 0.97)
        && held.as_f64().is_some_and(|s| (s - 0.91).abs() < 0.003)
        && released.as_f64().is_some_and(|s| (s - 1.).abs() < 0.003);
    json!({"ok":ok,"tapMin":tap,"hold":held,"released":released,"scale":0.6})
}

// Exercise the real prayer -> bubble -> overlay bridge. Only the completion
// of the prayer text is accelerated, and only inside this fixture's WebView.
fn wave_pass(app: &AppHandle, interrupt: bool) -> Result<Value, &'static str> {
    use std::time::Instant;
    use windows::Win32::Foundation::POINT;

    app.emit_to("main", "expression", "prayer")
        .map_err(|_| "request")?;
    let id = (0..60)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(35));
            on_ui(app, |d| d.balloon.as_ref()?.content["typingId"].as_u64()).flatten()
        })
        .ok_or("prayer")?;
    let label = format!("prayer-wave-{id}");
    let bubble = app.get_webview_window("bubble").ok_or("bubble")?;
    let typed = format!("window.dragonGirl?.prayerTyped?.({id})");
    let (handle, host, pet) = (0..100)
        .find_map(|_| {
            let _ = bubble.eval(&typed);
            thread::sleep(Duration::from_millis(35));
            on_ui(app, |d| {
                let hwnd = d.wave.as_ref()?.hwnd?;
                let (_, host) = d.follower.target()?;
                if !native::visible(hwnd)
                    || native::rect(hwnd) != Some(host)
                    || d.balloon.is_some()
                    || d.bubble.is_some_and(native::visible)
                    || d.bubble_input
                        .as_ref()
                        .is_some_and(|input| native::visible(input.hwnd))
                {
                    return None;
                }
                Some((hwnd.0 as isize, host, native::rect(d.pet)?))
            })
            .flatten()
        })
        .ok_or("window-or-bubble")?;
    let start = Instant::now();
    let hwnd = HWND(handle as _);
    let [x, y, r, b] = host;
    let point = POINT {
        x: x + (r - x) / 2,
        y: y + (b - y) / 2,
    };
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let needed = (WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW).0;
        if style & needed != needed
            || GetForegroundWindow() == hwnd
            || WindowFromPoint(point) == hwnd
        {
            return Err("focus-or-hit");
        }
    }

    let mut outside = Value::Null;
    if interrupt {
        app.emit_to("main", "pet-click", false)
            .map_err(|_| "click")?;
    } else {
        // Read a small downsample of this test canvas, never desktop pixels.
        // Map canvas coordinates back to physical pixels, even at the 5 MP cap.
        let page = app.get_webview_window(&label).ok_or("page")?;
        let probe = r#"(() => {
            const [x,y,r,b] = HOST, [pl,pt,pr,pb] = PET;
            const src = document.querySelector('canvas');
            if (!src?.width || !src.height) return;
            const dest = document.createElement('canvas');
            dest.width=240; dest.height=160;
            const ctx=dest.getContext('2d');
            ctx.drawImage(src,0,0,240,160);
            const data=ctx.getImageData(0,0,240,160).data;
            let outside=0;
            for (let i=0; i<data.length; i+=4) {
                if (data[i+3]<24 || data[i+2]-data[i+1]<20) continue;
                const sx=x+((i/4)%240+.5)*(r-x)/240;
                const sy=y+(Math.floor(i/960)+.5)*(b-y)/160;
                if (sx<pl-4 || sx>pr+4 || sy<pt-4 || sy>pb+4) outside++;
            }
            window.__TAURI__.core.invoke('check_view',{report:{outside,canvas:[src.width,src.height]}});
        })()"#.replace("HOST", &json!(host).to_string()).replace("PET", &json!(pet).to_string());
        for _ in 0..12 {
            thread::sleep(Duration::from_millis(180));
            page.eval(&probe).map_err(|_| "read-canvas")?;
            thread::sleep(Duration::from_millis(40));
            if let Some(report) = app.state::<Report>().0.lock().unwrap().get(&label) {
                if report["outside"].as_u64().unwrap_or_default() > 16 {
                    outside = report.clone();
                    break;
                }
            }
        }
        if outside.is_null() {
            return Err("no-pixels-outside-pet");
        }
    }
    let limit = Duration::from_millis(if interrupt { 1800 } else { 9500 });
    while start.elapsed() < limit {
        let gone = on_ui(app, |d| d.wave.is_none()) == Some(true)
            && app.get_webview_window(&label).is_none()
            && !unsafe { IsWindow(Some(hwnd)).as_bool() };
        if gone {
            let elapsed = start.elapsed().as_millis();
            if !interrupt && elapsed < 7400 {
                return Err("short-wave");
            }
            return Ok(
                json!({"window":[r-x,b-y],"pixels":outside,"closedMs":elapsed,
                "passThrough":true,"noActivate":true,"bubbleHidden":true}),
            );
        }
        thread::sleep(Duration::from_millis(40));
    }
    Err("window-not-destroyed")
}

fn wave_check(app: &AppHandle) -> Value {
    on_ui(app, |d| {
        if !d.prefs.follow {
            d.action("follow");
        }
    });
    if !(0..50).any(|_| {
        thread::sleep(Duration::from_millis(40));
        on_ui(app, |d| {
            d.follower.target().is_some() && native::visible(d.pet)
        }) == Some(true)
    }) {
        return json!({"ok":false,"step":"no-codex-host"});
    }
    let first = match wave_pass(app, false) {
        Ok(report) => report,
        Err(step) => return json!({"ok":false,"step":step}),
    };
    match wave_pass(app, true) {
        Ok(second) => json!({"ok":true,"natural":first,"interrupted":second}),
        Err(step) => json!({"ok":false,"natural":first,"step":step}),
    }
}

// Optional long test. Use the real WebView and a synthetic interaction in this
// fixture only. No desktop pointer movement, keystrokes or foreground changes.
fn first_frame(app: &AppHandle) -> Option<u128> {
    app.state::<Report>().0.lock().unwrap().remove("bubble");
    let start = std::time::Instant::now();
    app.emit_to("main", "pet-click", false).ok()?;
    let page = loop {
        if start.elapsed() > Duration::from_secs(4) {
            return None;
        }
        if let Some(view) = app.get_webview_window("bubble") {
            break view;
        }
        thread::sleep(Duration::from_millis(5));
    };
    while start.elapsed() < Duration::from_secs(5) {
        let _=page.eval(r##"if (!window.__timing && window.__TAURI__ && document.body?.dataset.ready === 'true' && document.querySelector('#message')?.textContent.trim()) {
            window.__timing=true;
            requestAnimationFrame(()=>requestAnimationFrame(()=>window.__TAURI__.core.invoke('check_view',{report:{frame:true}})));
        }"##);
        thread::sleep(Duration::from_millis(8));
        if app
            .state::<Report>()
            .0
            .lock()
            .unwrap()
            .get("bubble")
            .is_some_and(|r| r["frame"] == true)
        {
            let delay = start.elapsed().as_millis();
            let kind = on_ui(app, |d| {
                d.balloon.as_ref().map(|b| b.content["kind"].clone())
            })??;
            if !matches!(kind.as_str(), Some("usage" | "task-time")) {
                return None;
            }
            return (bubble_message(
                app,
                if kind == "usage" {
                    "usage"
                } else {
                    "task-time"
                },
                false,
            ) && bubble_message(app, "speech", false)
                && bubble_message(app, "hidden", false))
            .then_some(delay);
        }
    }
    None
}

fn idle_check(app: &AppHandle, log: &Path) -> Value {
    // Force expiry for the cold control, then exercise the real 30 s idle path.
    on_ui(app, |d| {
        d.bubble_idle = Some(std::time::Instant::now() - Duration::from_secs(31));
        d.place_bubble(false);
    });
    thread::sleep(Duration::from_millis(400));
    if app.get_webview_window("bubble").is_some() {
        return json!({"ok":false,"step":"cold-setup"});
    }
    let cold = first_frame(app);
    if cold.is_none() {
        return json!({"ok":false,"step":"cold-input"});
    }
    let _ = fs::write(log, r#"{"stage":"bubble-hidden"}"#);
    thread::sleep(Duration::from_secs(31));
    let released = app.get_webview_window("bubble").is_none()
        && on_ui(app, |d| {
            d.bubble_input.is_none() && d.bubble.is_none() && d.balloon.is_none()
        })
        .unwrap_or(false);
    if !released {
        return json!({"ok":false,"step":"release","coldMs":cold});
    }
    // Give the external process-tree sampler a quiet interval before warming.
    let _ = fs::write(log, r#"{"stage":"bubble-released"}"#);
    thread::sleep(Duration::from_secs(4));
    on_ui(app, |d| d.warm_bubble());
    thread::sleep(Duration::from_millis(350));
    let warm = on_ui(app, |d| {
        d.bubble.is_some() && d.balloon.is_none() && !native::visible(d.bubble.unwrap())
    })
    .unwrap_or(false);
    let primed = first_frame(app);
    json!({"ok":warm && primed.is_some(),"releasedAfter31s":released,"coldMs":cold,
        "preparationMs":350,"hiddenBeforeClick":warm,"primedMs":primed})
}

// Exercise native menu resources and real WebView teardown repeatedly. The
// long idle check above separately verifies the unmodified timeout.
fn lifecycle(app: &AppHandle, count: usize) -> Value {
    let mut longest = 0;
    for round in 0..count {
        if exercise_popups(app) != 3 {
            return json!({"ok":false,"round":round,"step":"popup"});
        }
        on_ui(app, |d| {
            d.bubble_idle = Some(std::time::Instant::now() - Duration::from_secs(31));
            d.place_bubble(false);
        });
        for _ in 0..50 {
            if app.get_webview_window("bubble").is_none() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if app.get_webview_window("bubble").is_some()
            || on_ui(app, |d| {
                d.bubble_input.is_none() && d.bubble.is_none() && d.balloon.is_none()
            }) != Some(true)
        {
            return json!({"ok":false,"round":round,"step":"destroy"});
        }
        let Some(ms) = first_frame(app) else {
            return json!({"ok":false,"round":round,"step":"reopen"});
        };
        longest = longest.max(ms);
    }
    json!({"ok":true, "cycles":count,"popups":2*count, "maxReopenMs":longest})
}

// Drive only this isolated sample's event listeners. Never move the mouse or
// send input to the foreground app. The regular --sample keeps its idle load.
pub fn animate_sample(app: AppHandle, dir: &Path) {
    let log = dir.join("animation.json");
    app.manage(Report::default());
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(5));
        let Some(page) = app.get_webview_window("main") else {
            return;
        };
        if page
            .eval(include_str!("../tests/webview-pacing.js"))
            .is_err()
        {
            return;
        }
        let start = std::time::Instant::now();
        let mut previous = None;
        loop {
            let t = start.elapsed().as_secs_f64();
            if t >= 40.0 {
                break;
            }
            let phase = (t as u32 % 20) / 4;
            if previous != Some(phase) {
                previous = Some(phase);
                if let Some(name) = match phase {
                    1 => Some("heart"),
                    2 => Some("spiral-eyes"),
                    3 => Some("prayer"),
                    _ => None,
                } {
                    let _ = app.emit_to(
                        "main",
                        "expression",
                        json!({"name":name,"source":if name == "prayer" { "preview" } else { "task" }}),
                    );
                }
            }
            let _ = app.emit_to(
                "main",
                "pet-cursor",
                json!({"x":130.+460.*(t*3.).sin(),"y":110.+160.*(t*5.).cos()}),
            );
            thread::sleep(Duration::from_millis(32));
        }
        for _ in 0..40 {
            if let Some(result) = app.state::<Report>().0.lock().unwrap().get("main") {
                let _ = fs::write(&log, result.to_string());
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
}

fn check_waits(app: &AppHandle) -> Value {
    app.state::<Arc<Service>>().seed_wait_fixture();
    let mut report = Value::Null;
    let mut interrupted = None;
    for _ in 0..120 {
        thread::sleep(Duration::from_millis(55));
        if let Some(window) = app.get_webview_window("waits") {
            if window.is_visible().unwrap_or(false) {
                // Simulate an unexpected window loss with live pending cards.
                let Ok(hwnd) = window.hwnd() else { continue };
                if interrupted.is_none() {
                    if window.destroy().is_err() {
                        return json!({"ok":false,"step":"interrupt-inbox"});
                    }
                    interrupted = Some(hwnd);
                    continue;
                }
                if interrupted == Some(hwnd) {
                    continue;
                }
                let _ = window.eval(include_str!("../tests/wait-smoke.js"));
            }
        }
        if let Some(value) = app
            .state::<Report>()
            .0
            .lock()
            .unwrap()
            .get("waits")
            .cloned()
        {
            if value["ok"] != true {
                return value;
            }
            report = value;
            if app.get_webview_window("waits").is_none() {
                return report;
            }
        }
    }
    json!({"ok":false,"step":"wait-window-timeout","report":report})
}

pub fn start(app: AppHandle, dir: &Path) {
    let log = dir.join("integration.json");
    let _ = fs::write(&log, "{}");
    app.manage(Report::default());
    // Exercise a first click before the dashboard has registered its listeners.
    views::check_rust_release(&app);
    thread::spawn(move || {
        for tick in 0..90 {
            thread::sleep(Duration::from_millis(250));
            let current = app.state::<Report>();
            let service = app.state::<Arc<Service>>();
            let result = current.0.lock().unwrap().clone();
            if tick % 4 == 0 {
                for name in ["main", "bubble", "dashboard"] {
                    if let Some(view) = app.get_webview_window(name) {
                        let _ = view.eval(include_str!("../tests/webview-smoke.js"));
                    }
                }
                if result.get("main").is_some_and(|v| v["ok"] == true)
                    && !result.contains_key("bubble")
                {
                    let _ = app.emit_to("main", "expression", "speak");
                }
            }
            if result.len() == 3 || tick == 89 {
                let ready = result.len() == 3
                    && result.values().all(|v| v["ok"] == true)
                    && service.ready.load(Ordering::Acquire);
                let menu = if ready {
                    check_menus(&app)
                } else {
                    Value::Null
                };
                let desktop = if ready && menu["ok"] == true {
                    check_desktop_stack(&app)
                } else {
                    Value::Null
                };
                let input = if ready && menu["ok"] == true {
                    check_bubble_input(&app)
                } else {
                    Value::Null
                };
                let waits = if ready && menu["ok"] == true && input["ok"] == true {
                    check_waits(&app)
                } else {
                    Value::Null
                };
                let basic =
                    ready && menu["ok"] == true && input["ok"] == true && waits["ok"] == true;
                let idle = if basic && std::env::args().any(|v| v == "--idle-test") {
                    idle_check(&app, &log)
                } else {
                    Value::Null
                };
                let cycles = std::env::args()
                    .find_map(|s| s.strip_prefix("--cycles=")?.parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(100);
                let stress = if basic && cycles > 0 {
                    lifecycle(&app, cycles)
                } else {
                    Value::Null
                };
                let press = if basic {
                    press_check(&app)
                } else {
                    Value::Null
                };
                let wave = if basic && std::env::args().any(|v| v == "--wave-test") {
                    Some(wave_check(&app))
                } else {
                    None
                };
                let passed = basic
                    && desktop["ok"] == true
                    && press["ok"] == true
                    && (idle.is_null() || idle["ok"] == true)
                    && (stress.is_null() || stress["ok"] == true)
                    && wave.as_ref().is_none_or(|r| r["ok"] == true);
                let mut summary = json!({"ok":passed,"views":result,"menu":menu,"desktopStack":desktop,"bubbleInput":input,"idle":idle,"stress":stress,"press":press,"nativeBackend":service.ready.load(Ordering::Acquire)});
                summary["waits"] = waits;
                if let Some(report) = wave {
                    summary["wave"] = report;
                }
                let _ = fs::write(&log, summary.to_string());
                app.exit(if passed { 0 } else { 2 });
                return;
            }
            if tick % 4 == 1 {
                let path = log.clone();
                let _ = app.run_on_main_thread(move || {
                    native::edit(|d| {
                        let _ = fs::write(
                            &path,
                            json!({"views":result,"portrait":d.mask.is_some()}).to_string(),
                        );
                    })
                });
            }
        }
    });
}
