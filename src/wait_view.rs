//! A single, lazy, non-activating overlay owns both the star envelope and list.
//! Clip the HWND to the two controls so the gap passes clicks through to Codex.
use crate::{geometry::Mask, native, Desktop};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{
        CombineRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, RGN_ERROR, RGN_OR,
    },
    UI::WindowsAndMessaging::*,
};

#[derive(Default)]
pub struct Inbox {
    pub hwnd: Option<HWND>,
    rows: Value,
    expanded: bool,
    opening: bool,
    ready: bool,
    retry: Option<Instant>,
    layout: Option<Layout>,
    dirty: bool,
}

// Logical pixels relative to the top left of the pet, including on secondary monitors.
type Rect = [i32; 4];
#[derive(Clone, Copy, PartialEq, Debug)]
struct Layout {
    frame: Rect,
    badge: Rect,
    list: Option<Rect>,
    dpi: u32,
}

fn layout(mask: &Mask, [left, top, w, h]: Rect, dpi: u32, count: usize, named: bool) -> Layout {
    let (right, bottom) = (left + w, top + h);
    let size = (mask.width / 5).clamp(36, 44).min(w).min(h);
    let side = -left < size / 2 && right - mask.width >= size / 2;
    let anchor = (mask.width * 105 + 500) / 1000 - 12;
    let center = if side { mask.width - anchor } else { anchor };
    let y0 = (mask.height * 9 + 50) / 100 + 12 - size / 2;
    let mut x = 0;
    let mut y = 0;
    for step in (0..=32).step_by(2) {
        x = (center - size / 2 + if side { step } else { -step }).clamp(left, right - size);
        y = (y0 - step).clamp(top, bottom - size);
        // Leave headwear and horns clear, even when the portrait is mirrored.
        if !(-2..=size + 2).step_by(2).any(|dy| {
            (-2..=size + 2).step_by(2).any(|dx| {
                !(dy * 100 < size * 21 && dx * 100 < size * 45
                    || dy * 100 > size * 58 && dx * 100 > size * 85)
                    && mask.opaque_at(x + dx, y + dy)
            })
        }) {
            break;
        }
    }
    let (mut l, mut t, mut r, mut b) = (x, y, x + size, y + size);
    let mut list = None;
    if count > 0 {
        let width = (if named { 396 } else { 316 }).min((w - 12).max(1));
        let height = (54 + 64 * count.min(4) as i32).min((h - 12).max(1));
        let before = x.min(0) - left;
        let after = right - (x + size).max(mask.width);
        let (lx, ly) = if before.max(after) >= width + 14 {
            let lx = if before >= after {
                x.min(0) - 10 - width
            } else {
                (x + size).max(mask.width) + 10
            };
            (lx, (mask.height - height).min(0))
        } else {
            let ly = if y - top > bottom - y - size {
                y - height - 10
            } else {
                y + size + 10
            };
            ((mask.width - width) / 2, ly)
        };
        let lx = lx.clamp(left + 6, (right - 6 - width).max(left + 6));
        let ly = ly.clamp(top + 6, (bottom - 6 - height).max(top + 6));
        l = l.min(lx);
        t = t.min(ly);
        r = r.max(lx + width);
        b = b.max(ly + height);
        list = Some([lx - l, ly - t, width, height]);
    }
    Layout {
        frame: [l, t, r - l, b - t],
        badge: [x - l, y - t, size, size],
        list,
        dpi,
    }
}

impl Layout {
    fn clip(&self, hwnd: HWND) -> bool {
        let px = |v: i32| (v * self.dpi as i32 + 48) / 96;
        unsafe {
            let rounded = |[x, y, w, h]: Rect, r| {
                CreateRoundRectRgn(
                    px(x),
                    px(y),
                    px(x + w) + 1,
                    px(y + h) + 1,
                    px(2 * r),
                    px(2 * r),
                )
            };
            let region = rounded(self.badge, 9);
            if region.is_invalid() {
                return false;
            }
            if let Some(rect) = self.list {
                let panel = rounded(rect, 20);
                let merged = !panel.is_invalid()
                    && CombineRgn(Some(region), Some(region), Some(panel), RGN_OR) != RGN_ERROR;
                let _ = DeleteObject(panel.into());
                if !merged {
                    let _ = DeleteObject(region.into());
                    return false;
                }
            }
            if SetWindowRgn(hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
                return false;
            }
            true
        }
    }
}

#[tauri::command]
pub fn wait_panel(window: WebviewWindow, action: String) -> Result<(), String> {
    if window.label() != "waits" || !matches!(action.as_str(), "ready" | "expand" | "close") {
        return Err("无效待办操作".into());
    }
    window
        .run_on_main_thread(move || {
            native::edit(|d| {
                match action.as_str() {
                    "ready" => {
                        d.waits.ready = true;
                        d.waits.dirty = true;
                    }
                    "expand" => d.waits.expanded = true,
                    _ => d.waits.expanded = false,
                }
                d.place_waits();
            })
        })
        .map_err(|e| e.to_string())
}

impl Desktop {
    pub fn update_waits(&mut self, rows: Value) {
        self.waits.rows = rows;
        self.waits.dirty = true;
        self.place_waits();
    }

    fn open_waits(&mut self) {
        let app = self.app.clone();
        self.waits.opening = true;
        self.waits.ready = false;
        std::thread::spawn(move || {
            let built = crate::rendering::configure(
                &app,
                WebviewWindowBuilder::new(&app, "waits", WebviewUrl::App("wait-list.html".into())),
            )
            .title("大肥龙 · 待处理")
            .visible(false)
            .focused(false)
            .focusable(false)
            .transparent(true)
            .decorations(false)
            .shadow(false)
            .resizable(false)
            .skip_taskbar(true)
            .disable_drag_drop_handler()
            .inner_size(44., 44.)
            .on_navigation(|u| {
                u.host_str() == Some("tauri.localhost") && matches!(u.scheme(), "http" | "https")
            })
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .build();
            let _ = app.run_on_main_thread(move || {
                native::edit(|d| {
                    d.waits.opening = false;
                    if let Ok(view) = built {
                        if let Ok(hwnd) = view.hwnd() {
                            unsafe {
                                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, d.pet.0 as isize);
                                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                                SetWindowLongPtrW(
                                    hwnd,
                                    GWL_EXSTYLE,
                                    (style | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize,
                                );
                            }
                            d.waits.hwnd = Some(hwnd);
                            d.waits.retry = None;
                            d.place_waits();
                            return;
                        }
                        let _ = view.destroy();
                    }
                    d.log.error("无法打开待处理列表");
                    d.waits.retry = Some(Instant::now() + Duration::from_secs(10));
                })
            });
        });
    }

    pub fn place_waits(&mut self) {
        // A destroyed WebView must not leave its stale HWND in the stacking or
        // positioning code. The backend still owns the current pending rows.
        if self
            .waits
            .hwnd
            .is_some_and(|hwnd| !unsafe { IsWindow(Some(hwnd)).as_bool() })
        {
            self.waits = Inbox {
                rows: std::mem::take(&mut self.waits.rows),
                ..Inbox::default()
            };
        }
        let rows = self
            .waits
            .rows
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if rows.is_empty() {
            self.waits.expanded = false;
            if let Some(hwnd) = self.waits.hwnd {
                native::show(hwnd, false);
                if let Some(view) = self.app.get_webview_window("waits") {
                    if view.destroy().is_err() {
                        return;
                    }
                }
                self.waits = Inbox::default();
            }
            return;
        }
        if self.showing != Some(true) || !native::visible(self.pet) {
            if let Some(hwnd) = self.waits.hwnd {
                native::show(hwnd, false)
            }
            return;
        }
        let Some(hwnd) = self.waits.hwnd else {
            if !self.waits.opening && self.waits.retry.is_none_or(|at| Instant::now() >= at) {
                self.open_waits()
            }
            return;
        };
        let (Some(mask), Some(screen), Some([x, y, ..])) =
            (&self.mask, self.current_screen, native::rect(self.pet))
        else {
            return;
        };
        if !self.waits.ready {
            return;
        }
        let expanded = self.waits.expanded;
        let next = layout(
            mask,
            screen.relative_work_area([x, y]),
            screen.dpi,
            if expanded { rows.len() } else { 0 },
            expanded
                && rows
                    .iter()
                    .any(|r| r["instance"].as_str().is_some_and(|n| !n.is_empty())),
        );
        let [l, t, w, h] = next.frame;
        let (pos, size) = screen.bubble_frame([x, y], [l, t], [w, h]);
        if !native::position(hwnd, pos, size) {
            native::show(hwnd, false);
            return;
        }
        if self.waits.layout != Some(next) || self.waits.dirty {
            if self.waits.layout != Some(next) && !next.clip(hwnd) {
                native::show(hwnd, false);
                return;
            }
            let model = json!({"badge":next.badge,"list":next.list,"count":rows.len(),
                "rows":if expanded {rows} else {&[]}});
            if self.app.emit_to("waits", "wait-model", model).is_err() {
                return;
            }
            self.waits.layout = Some(next);
            self.waits.dirty = false;
        }
        let opening = !native::visible(hwnd);
        let below = self
            .bubble_input
            .as_ref()
            .map(|v| v.hwnd)
            .filter(|h| native::visible(*h))
            .unwrap_or(self.input.hwnd);
        native::stack_above(hwnd, below);
        if opening {
            self.sync_desktop_stack(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_envelope_and_inbox_on_small_and_offset_screens() {
        for width in [130, 260, 390] {
            let mask = Mask::parse(width, width, &"1".repeat((width * width) as usize)).unwrap();
            for [left, top, w, h] in [
                [-1200, -650, 1600, 1040],
                [0, 0, 1920, 1080],
                [-60, -100, 480, 520],
                [-10, -25, 320, 250],
            ] {
                for count in [0, 1, 4, 30] {
                    let model = layout(&mask, [left, top, w, h], 144, count, true);
                    let [x, y, mw, mh] = model.frame;
                    assert!(x >= left && y >= top && x + mw <= left + w && y + mh <= top + h);
                    if left == 0 {
                        assert!(x + model.badge[0] > width / 2)
                    }
                    assert_eq!(model.list.is_none(), count == 0);
                    if let Some([_, _, cw, ch]) = model.list {
                        assert!(cw <= 396 && ch <= 310)
                    }
                }
            }
        }
    }
}
