//! A transient, click-through WebView directly above the original Codex host.
//! All HWND access stays on the UI thread; the renderer owns the animation clock.
use crate::{native, views, Desktop};
use serde_json::json;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::HWND;

const LOAD_LIMIT: Duration = Duration::from_millis(2500);
// Upstream draws 8 seconds. Allow time for the last frame and its IPC message.
const PLAY_LIMIT: Duration = Duration::from_millis(8700);
type Frame = [i32; 4];

pub(crate) struct Wave {
    id: u64,
    host: isize,
    deadline: Instant,
    pub(crate) hwnd: Option<HWND>,
    last: Option<(Frame, Frame)>,
}

fn label(id: u64) -> String {
    format!("prayer-wave-{id}")
}

fn report(app: &AppHandle, id: u64, started: bool) {
    let _ = app.emit_to(
        "main",
        "prayer-wave-state",
        json!({ "id": id, "started": started }),
    );
}

// Normalize physical pixels against the overlay, not the pet's DPI. The
// browser maps this rectangle to CSS coordinates using its own viewport.
fn relative([x, y, r, b]: Frame, [l, t, right, bottom]: Frame) -> serde_json::Value {
    let w = f64::from(right - l);
    let h = f64::from(bottom - t);
    json!({
        "left": f64::from(x-l)/w, "top": f64::from(y-t)/h,
        "width": f64::from(r-x)/w, "height": f64::from(b-y)/h
    })
}

impl Desktop {
    fn begin_wave(&mut self, id: u64) {
        if self.wave.as_ref().is_some_and(|w| w.id == id) {
            return;
        }
        let current = self
            .balloon
            .as_ref()
            .is_some_and(|b| b.content["kind"] == "prayer" && b.content["typingId"] == id);
        if !current || !self.visible || !native::visible(self.pet) {
            report(&self.app, id, false);
            return;
        }
        self.end_wave();
        self.track_host();
        let Some((host, _)) = self.follower.wave_target(self.prefs.follow) else {
            report(&self.app, id, false);
            return;
        };
        self.wave = Some(Wave {
            id,
            host,
            deadline: Instant::now() + LOAD_LIMIT,
            hwnd: None,
            last: None,
        });
        let app = self.app.clone();
        // Do not synchronously build WebView2 while handling an IPC request.
        std::thread::spawn(move || {
            let view = create(&app, id);
            let _ = app.run_on_main_thread(move || {
                native::edit(|d| {
                    let pending = d.wave.as_ref().is_some_and(|w| w.id == id);
                    if let Some(page) = view {
                        if !pending {
                            let _ = page.destroy();
                        }
                    } else if pending {
                        d.log.error("无法创建祈祷波纹窗口");
                        d.end_wave();
                    }
                })
            });
        });
    }

    pub(crate) fn end_wave(&mut self) {
        let Some(wave) = self.wave.take() else { return };
        if let Some(page) = self.app.get_webview_window(&label(wave.id)) {
            if let Some(hwnd) = wave.hwnd {
                native::show(hwnd, false);
            }
            let _ = page.destroy();
        }
        report(&self.app, wave.id, false);
    }

    // Return the overlay only after it is placed. Loading and playing are
    // both bound to one host ID, never retargeted during a window switch.
    fn sync_wave(&mut self) -> Option<HWND> {
        let wave = self.wave.as_mut()?;
        let (host, bounds @ [x, y, right, bottom]) =
            self.follower.wave_target(self.prefs.follow)?;
        if host != wave.host || right <= x || bottom <= y || Instant::now() >= wave.deadline {
            return None;
        }
        let hwnd = wave.hwnd?;
        let pet = native::rect(self.pet)?;
        let first = wave.last.is_none();
        if !native::position(hwnd, [x, y], [right - x, bottom - y]) {
            return None;
        }
        native::stack_above(hwnd, HWND(host as _));
        if wave.last != Some((bounds, pet)) {
            self.app
                .emit_to(label(wave.id), "wave-origin", relative(pet, bounds))
                .ok()?;
            wave.last = Some((bounds, pet));
        }
        if first {
            wave.deadline = Instant::now() + PLAY_LIMIT;
            report(&self.app, wave.id, true);
        }
        Some(hwnd)
    }

    pub(crate) fn stack_with_wave(&mut self) {
        if let Some(wave) = &self.wave {
            let loading = wave.hwnd.is_none()
                && Instant::now() < wave.deadline
                && self
                    .follower
                    .wave_target(self.prefs.follow)
                    .is_some_and(|(host, _)| host == wave.host);
            if !loading {
                if let Some(hwnd) = self.sync_wave() {
                    if self.prefs.follow {
                        native::stack_above(self.pet, hwnd);
                    }
                    return;
                }
                self.end_wave();
            }
        }
        if self.prefs.follow {
            self.follower.stack(self.pet.0 as isize);
        }
    }
}

fn create(app: &AppHandle, id: u64) -> Option<WebviewWindow> {
    // Share the transparent bubble's runtime flags and non-activating window
    // styles, but give each wave its own label, lifetime and no input surface.
    let mut config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "bubble")?
        .clone();
    config.label = label(id);
    config.url = WebviewUrl::App("src/renderer/prayer-wave.html".into());
    config.title = "祈祷波纹".into();
    crate::rendering::configure(app, WebviewWindowBuilder::from_config(app, &config).ok()?)
        .build()
        .ok()
}

#[tauri::command]
pub fn prayer_wave(window: WebviewWindow, id: u64, cancel: bool) -> Result<(), String> {
    if window.label() != "main" {
        return Err("invalid window".into());
    }
    window
        .run_on_main_thread(move || {
            native::edit(|d| {
                if !cancel {
                    d.begin_wave(id);
                } else if d.wave.as_ref().is_some_and(|w| w.id == id) {
                    d.end_wave();
                }
            })
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn wave_ready(window: WebviewWindow) {
    let app = window.app_handle().clone();
    let _ = app.run_on_main_thread(move || {
        native::edit(|d| {
            let Some(wave) = d.wave.as_mut().filter(|w| label(w.id) == window.label()) else {
                return;
            };
            if wave.hwnd.is_some() {
                return;
            }
            match views::attach_overlay(&window, None) {
                Ok(hwnd) => {
                    wave.hwnd = Some(hwnd);
                    d.refresh();
                }
                Err(_) => d.end_wave(),
            }
        })
    });
}

#[tauri::command]
pub fn wave_finished(window: WebviewWindow) {
    let caller = window.label().to_string();
    let _ = window.run_on_main_thread(move || {
        native::edit(|d| {
            if d.wave.as_ref().is_some_and(|w| label(w.id) == caller) {
                d.end_wave();
            }
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_origin_handles_negative_monitors_and_resizing() {
        let host = [-1800, -120, 0, 880];
        let pet = [-234, 670, 0, 880];
        let anchor = relative(pet, host);
        assert_eq!(
            anchor,
            json!({"left":0.87,"top":0.79,"width":0.13,"height":0.21})
        );
        assert_eq!(relative(pet.map(|x| x * 2), host.map(|x| x * 2)), anchor);
        let offscreen = relative([-2050, -300, -1894, -161], host);
        assert!(offscreen["left"].as_f64().unwrap() < 0.);
    }
}
