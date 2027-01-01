use crate::{backend::Service, dialogs, geometry::Screen, native, Desktop};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

// Do not keep a second WebView resident forever. Start it while the user
// approaches the portrait, before button-up, and reclaim it after inactivity.
const BUBBLE_IDLE: Duration = Duration::from_secs(30);
#[derive(Default)]
pub struct Approach {
    last: Option<[i32; 2]>,
}
impl Approach {
    fn moving_near(&mut self, point: [i32; 2], [l, t, r, b]: [i32; 4], dpi: u32) -> bool {
        if self.last.replace(point) == Some(point) {
            return false;
        }
        let margin = (144 * dpi / 96) as i32;
        let [x, y] = point;
        x >= l - margin && x < r + margin && y >= t - margin && y < b + margin
    }
}

fn facing(center: i32, area: Option<[i32; 4]>, dpi: u32, pressed: bool, previous: bool) -> bool {
    let Some([l, _, r, _]) = area else {
        return previous;
    };
    let distance = 2 * center - l - r;
    if pressed || distance.abs() * 96 <= 24 * dpi as i32 {
        previous
    } else {
        distance < 0
    }
}

#[derive(Default)]
pub struct BubbleState(Mutex<Value>);

#[derive(serde::Deserialize)]
struct Bounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(serde::Deserialize)]
pub struct Balloon {
    bounds: Bounds,
    hit: [f64; 4],
    #[serde(flatten)]
    pub content: Value,
}

#[tauri::command]
pub fn bubble(window: WebviewWindow, model: Option<Balloon>) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    if let Some(Balloon { bounds: b, hit, .. }) = &model {
        if !hit.iter().all(|v| v.is_finite() && *v >= 0.)
            || hit[0] >= hit[2]
            || hit[1] >= hit[3]
            || hit[2] > f64::from(b.width)
            || hit[3] > f64::from(b.height)
            || !(-1024..=1024).contains(&b.x)
            || !(-1024..=1024).contains(&b.y)
            || !(1..=1024).contains(&b.width)
            || !(1..=1024).contains(&b.height)
        {
            return Err("无效的气泡位置".into());
        }
    }
    window
        .run_on_main_thread(move || {
            native::edit(|d| {
                d.balloon = model.filter(|_| d.showing != Some(false));
                d.place_bubble(true);
            })
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn bubble_ready(window: WebviewWindow) -> Value {
    if window.label() != "bubble" {
        return Value::Null;
    }
    window.state::<BubbleState>().0.lock().unwrap().clone()
}

impl Desktop {
    pub fn pet_visibility(&mut self, visible: bool) {
        if self.showing.replace(visible) == Some(visible) {
            return;
        }
        let _ = self.app.emit_to("main", "pet-visible", visible);
        if !visible {
            self.balloon = None;
            self.place_bubble(true);
        }
    }
    pub fn warm_bubble(&mut self) {
        if !self.speech
            || self.log.testing()
            || !native::visible(self.pet)
            || self.bubble_pending
            || self.balloon.is_some()
        {
            return;
        }
        // Avoid tearing down the hidden page in the middle of a click
        // if the pointer arrived just before the 30-second deadline.
        if let Some(idle) = self.bubble_idle.as_mut() {
            let grace = Duration::from_secs(2);
            if idle.elapsed() > BUBBLE_IDLE - grace {
                *idle = Instant::now() - (BUBBLE_IDLE - grace);
            }
        }
        if self.bubble.is_none() {
            self.bubble_pending = true;
            open_bubble(self.app.clone());
        }
    }

    pub fn place_bubble(&mut self, changed: bool) {
        let Some(model) = self.balloon.as_ref().filter(|_| native::visible(self.pet)) else {
            let Some(bubble) = self.bubble else { return };
            if !changed
                && self
                    .bubble_idle
                    .is_some_and(|hidden| hidden.elapsed() < BUBBLE_IDLE)
            {
                return;
            }
            if let Some(input) = &mut self.bubble_input {
                input.hide();
            }
            native::show(bubble, false);
            if changed {
                *self.app.state::<BubbleState>().0.lock().unwrap() = Value::Null;
                let _ = self.app.emit_to("bubble", "bubble", Value::Null);
            }
            let hidden = self.bubble_idle.get_or_insert_with(Instant::now);
            if hidden.elapsed() >= BUBBLE_IDLE {
                if let Some(page) = self.app.get_webview_window("bubble") {
                    if page.destroy().is_err() {
                        *hidden = Instant::now();
                        return;
                    }
                }
                self.bubble_idle = None;
                self.bubble_input = None;
                self.bubble = None;
                *self.app.state::<BubbleState>().0.lock().unwrap() = Value::Null;
            }
            return;
        };
        self.bubble_idle = None;
        let Some(bubble) = self.bubble else {
            if !self.bubble_pending {
                self.bubble_pending = true;
                open_bubble(self.app.clone());
            }
            return;
        };
        let (Some([l, t, ..]), Some(screen)) = (native::rect(self.pet), self.current_screen) else {
            return;
        };
        // Follow the pet immediately during a host move. The WebView only needs
        // to update the relative bounds when the shared placement rules change.
        let bounds = &model.bounds;
        let (pos, size) =
            screen.bubble_frame([l, t], [bounds.x, bounds.y], [bounds.width, bounds.height]);
        if !native::position(bubble, pos, size) {
            if let Some(input) = &mut self.bubble_input {
                input.hide();
            }
            native::show(bubble, false);
            return;
        }
        let opening = !native::visible(bubble);
        if changed || opening {
            *self.app.state::<BubbleState>().0.lock().unwrap() = model.content.clone();
            let _ = self.app.emit_to("bubble", "bubble", &model.content);
        }
        native::stack_above(bubble, self.input.hwnd);
        if let Some(input) = &mut self.bubble_input {
            let physical = model
                .hit
                .map(|n| (n * f64::from(screen.dpi) / 96.).round() as i32);
            if !input.sync(bubble, pos, size, physical) {
                self.log.error("无法对齐气泡点击区域");
            }
        }
        if opening {
            self.sync_desktop_stack(true);
        }
    }

    pub fn update_cursor(&mut self) {
        if !native::visible(self.pet) {
            return;
        }
        let (Some(mask), Some([x, y]), Some([l, t, r, b])) =
            (self.mask.as_ref(), native::cursor(), native::rect(self.pet))
        else {
            return;
        };
        if r <= l || b <= t {
            return;
        }
        let center = [(l + r) / 2, (t + b) / 2];
        let limits = self
            .follower
            .target()
            .filter(|_| self.prefs.follow)
            .map(|h| h.1)
            .or_else(|| self.current_screen.map(|s| s.area));
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.pet) }.max(96);
        let left = facing(
            center[0],
            limits,
            dpi,
            self.press.is_some(),
            self.cursor.is_some_and(|p| p.2),
        );
        let point = (
            (x - l) * mask.width / (r - l),
            (y - t) * mask.height / (b - t),
            left,
        );
        if self.bubble_approach.moving_near([x, y], [l, t, r, b], dpi)
            && self.press.is_none()
            && self.service.interactive()
        {
            self.warm_bubble();
        }
        if self.cursor != Some(point) {
            self.cursor = Some(point);
            let _ = self.app.emit_to(
                "main",
                "pet-cursor",
                json!({"x":point.0,"y":point.1,"facingLeft":point.2}),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn freeze_during_drag_then_flip_beyond_twelve_logical_pixels() {
        let area = Some([-1000, 0, 0, 1000]);
        assert!(facing(-476, area, 192, false, true));
        assert!(!facing(-475, area, 192, false, true));
        assert!(!facing(-513, area, 96, true, false));
        assert!(facing(-513, area, 96, false, false));
    }
    #[test]
    fn nearby_motion_primes_window_but_parked_cursor_allows_release() {
        let mut pointer = Approach::default();
        let frame = [100, 100, 360, 331];
        assert!(!pointer.moving_near([800, 300], frame, 96));
        assert!(pointer.moving_near([430, 300], frame, 96));
        assert!(!pointer.moving_near([430, 300], frame, 96));
        assert!(pointer.moving_near([210, 200], frame, 96));
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateRequest {
    Check,
    Cached,
}

// A new WebView may not yet have registered its event listener. Keep one
// request until the dashboard consumes it, even during window creation.
struct DashboardOpen {
    opening: bool,
    pending: Option<UpdateRequest>,
}
static DASHBOARD: Mutex<DashboardOpen> = Mutex::new(DashboardOpen {
    opening: false,
    pending: None,
});

pub fn check_rust_release(app: &AppHandle) {
    open_dashboard(
        app,
        crate::integration::active(app),
        Some(UpdateRequest::Check),
    );
}

pub fn show_cached_update(app: &AppHandle) {
    open_dashboard(
        app,
        crate::integration::active(app),
        Some(UpdateRequest::Cached),
    );
}

pub fn take_update_request() -> Option<UpdateRequest> {
    DASHBOARD.lock().unwrap().pending.take()
}

pub fn dashboard(app: &AppHandle, hidden: bool) {
    open_dashboard(app, hidden, None);
}

fn open_dashboard(app: &AppHandle, hidden: bool, request: Option<UpdateRequest>) {
    if !hidden {
        app.state::<Arc<Service>>().startup.retain();
    }
    // Decide before the WebView can consume the action. Only an ordinary
    // dashboard open may start an automatic check.
    let auto_check = {
        let mut state = DASHBOARD.lock().unwrap();
        if request.is_some() {
            state.pending = request;
        }
        if state.opening {
            return;
        }
        state.opening = true;
        !hidden && state.pending.is_none()
    };
    if auto_check {
        app.state::<Arc<Service>>()
            .notify("dashboard-open", json!({}));
    }
    let app = app.clone();
    // WebView2 window creation must not block a synchronous Tauri command.
    std::thread::spawn(move || {
        let result = if let Some(existing) = app.get_webview_window("dashboard") {
            if !hidden {
                let _ = existing.unminimize();
                crate::dashboard_fit::fit(&existing, None);
                let _ = existing.show();
                let _ = existing.set_focus();
            }
            Ok(existing)
        } else {
            let display = native::cursor().and_then(Screen::near);
            crate::rendering::configure_audio(
                &app,
                WebviewWindowBuilder::new(
                    &app,
                    "dashboard",
                    WebviewUrl::App("dashboard/index.html".into()),
                ),
            )
            .title("大肥龙 · 用量管理与设置")
            .inner_size(1160., 820.)
            .visible(false)
            .focused(false)
            .on_navigation(|url| {
                url.host_str() == Some("tauri.localhost")
                    && matches!(url.scheme(), "http" | "https")
            })
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .build()
            .inspect(|window| {
                crate::dashboard_fit::fit(window, display);
                if !hidden {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            })
        };
        let wake = {
            let mut state = DASHBOARD.lock().unwrap();
            state.opening = false;
            if result.is_err() {
                state.pending = None;
            }
            state.pending.is_some()
        };
        if result.is_err() {
            let _ = app.run_on_main_thread(|| native::edit(|d| d.log.error("无法打开管理页")));
        } else if wake {
            let _ = app.emit_to("dashboard", "menu-update-check", ());
        }
    });
}

#[tauri::command]
pub fn desktop(window: WebviewWindow, action: String, value: Option<Value>) -> Result<(), String> {
    if window.label() != "dashboard" {
        return Err("invalid window".into());
    }
    match action.as_str() {
        "open-url" if !window.state::<Arc<Service>>().fixture => {
            let hwnd = window.hwnd().map_err(|e| e.to_string())?;
            dialogs::open_url(hwnd, value.as_ref().and_then(Value::as_str).unwrap_or(""))
        }
        "hide" => window.close().map_err(|e| e.to_string()),
        "show-pet" | "toggle-pet" | "reset" => window
            .run_on_main_thread(move || {
                native::edit(|d| {
                    if action == "reset" {
                        d.action("reset")
                    } else if action == "toggle-pet" || !d.visible {
                        d.action("show")
                    }
                })
            })
            .map_err(|e| e.to_string()),
        _ => Err("不可用的桌面操作".into()),
    }
}

// A second WebView is only necessary while there is dialogue. Build it
// off the UI thread, then apply the latest model, even on rapid clicks.
fn open_bubble(app: AppHandle) {
    std::thread::spawn(move || {
        let page = app
            .config()
            .app
            .windows
            .iter()
            .find(|w| w.label == "bubble")
            .and_then(|config| WebviewWindowBuilder::from_config(&app, config).ok())
            .and_then(|builder| crate::rendering::configure(&app, builder).build().ok());
        let _ = app.run_on_main_thread(move || {
            native::edit(|d| {
                d.bubble_pending = false;
                d.bubble = page.and_then(|view| match attach_overlay(&view, Some(d.pet)) {
                    Ok(hwnd) => Some(hwnd),
                    Err(_) => {
                        // Release the label as well as the failed WebView, so
                        // the next click can create a fresh bubble.
                        let _ = view.destroy();
                        None
                    }
                });
                if let Some(hwnd) = d.bubble {
                    d.bubble_input = crate::bubble_input::BubbleInput::new(hwnd).ok();
                    if d.bubble_input.is_none() {
                        d.log.error("无法创建气泡点击区域");
                    }
                    d.place_bubble(true);
                } else {
                    d.balloon = None;
                    d.log.error("无法打开气泡窗口");
                }
            })
        });
    });
}

pub(crate) fn attach_overlay(page: &WebviewWindow, owner: Option<HWND>) -> tauri::Result<HWND> {
    page.set_ignore_cursor_events(true)?;
    let hwnd = page.hwnd()?;
    unsafe {
        if let Some(owner) = owner {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        }
        let styles = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let next = (styles
            | WS_EX_TOOLWINDOW.0
            | WS_EX_TRANSPARENT.0
            | WS_EX_NOACTIVATE.0
            | WS_EX_LAYERED.0)
            & !WS_EX_APPWINDOW.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
    }
    Ok(hwnd)
}
