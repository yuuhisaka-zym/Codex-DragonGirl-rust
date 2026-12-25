//! Screen geometry is physical throughout. Tauri's minimum size uses the
//! client area, whereas the title bar must also fit in the monitor work area.
use crate::{geometry::Screen, native};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, PhysicalSize, WebviewWindow};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed};

#[derive(Debug, PartialEq)]
struct Layout {
    origin: [i32; 2],
    size: [i32; 2],
    minimum: [i32; 2],
}
fn layout(screen: &Screen, frame: [i32; 4], initial: bool) -> Layout {
    let [l, t, r, b] = screen.area;
    let scaled = |n: i32| (n * screen.dpi as i32 + 48) / 96;
    let reserve = if screen.dpi > 96 { scaled(4) } else { 0 };
    let work = [r - l, b - t];
    let mut result = Layout {
        origin: [l, t],
        size: [0; 2],
        minimum: [0; 2],
    };
    for axis in 0..2 {
        let max = (work[axis] - reserve).max(1);
        let min = scaled([880, 660][axis]).min(max);
        result.minimum[axis] = min;
        let current = frame[axis + 2] - frame[axis];
        result.size[axis] = if initial {
            scaled([1160, 820][axis]).clamp(min, max)
        } else if current > work[axis] {
            max
        } else {
            current.max(min)
        };
        let slack = work[axis] - result.size[axis];
        result.origin[axis] += if initial {
            (slack + 1) / 2
        } else {
            (frame[axis] - screen.area[axis]).clamp(0, slack)
        };
    }
    result
}
fn spans_monitors(frame: [i32; 4], areas: impl Iterator<Item = [i32; 4]>, caption: i32) -> bool {
    let [l, t, r, b] = frame;
    let mut hits = 0;
    let mut reachable = false;
    for [x, y, right, bottom] in areas {
        if l < right && r > x && t < bottom && b > y {
            hits += 1;
            reachable |= t >= y && t + caption <= bottom;
        }
    }
    hits > 1 && reachable
}

pub fn fit(window: &WebviewWindow, initial: Option<Screen>) {
    let Ok(hwnd) = window.hwnd() else { return };
    if unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() }
        || window.is_fullscreen().unwrap_or(false)
    {
        return;
    }
    let Some(frame @ [l, t, r, b]) = native::rect(hwnd) else {
        return;
    };
    let opening = initial.is_some();
    let Some(screen) = initial.or_else(|| Screen::near([(l + r) / 2, (t + b) / 2])) else {
        return;
    };
    let target = layout(&screen, frame, opening);
    let Ok(client) = window.inner_size() else {
        return;
    };
    let border = [
        (r - l - client.width as i32).max(0),
        (b - t - client.height as i32).max(0),
    ];
    let [w, h] = target.minimum;
    let _ = window.set_min_size(Some(PhysicalSize::new(
        (w - border[0]).max(1) as u32,
        (h - border[1]).max(1) as u32,
    )));
    if !opening {
        let displays = window.available_monitors().unwrap_or_default();
        let areas = displays.iter().map(|display| {
            let area = display.work_area();
            let (x, y) = (area.position.x, area.position.y);
            [
                x,
                y,
                x + area.size.width as i32,
                y + area.size.height as i32,
            ]
        });
        if spans_monitors(frame, areas, (screen.dpi / 3) as i32) {
            return;
        }
    }
    native::position(hwnd, target.origin, target.size);
}

// Coalesce resize notifications. Do not pull a window back to a screen
// boundary while the user is still dragging its title bar.
pub fn schedule(app: &AppHandle) {
    static PENDING: AtomicBool = AtomicBool::new(false);
    static CHANGED: AtomicBool = AtomicBool::new(false);
    if app.get_webview_window("dashboard").is_none() {
        return;
    }
    CHANGED.store(true, Ordering::Release);
    if PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            CHANGED.store(false, Ordering::Release);
            std::thread::sleep(std::time::Duration::from_millis(180));
            if !CHANGED.load(Ordering::Acquire) {
                break;
            }
        }
        PENDING.store(false, Ordering::Release);
        if let Some(window) = app.get_webview_window("dashboard") {
            let _ = app.run_on_main_thread(move || fit(&window, None));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_high_dpi_screen_and_unplugged_display() {
        let screen = Screen {
            area: [-1280, -120, 0, 600],
            dpi: 192,
        };
        let next = layout(&screen, [1600, 50, 3600, 1500], false);
        assert_eq!(next.size, [1272, 712]);
        assert_eq!(next.minimum, next.size);
        assert_eq!(next.origin, [-1272, -112]);
        let normal = Screen {
            area: [0, 0, 1920, 1040],
            dpi: 96,
        };
        assert_eq!(layout(&normal, [0; 4], true).origin, [380, 110]);
        assert_eq!(layout(&normal, [80, 40, 1080, 840], false).origin, [80, 40]);
    }
    #[test]
    fn user_can_span_two_live_displays_if_the_title_is_accessible() {
        let monitors = [[-1920, 0, 0, 1080], [0, 0, 1920, 1080]];
        assert!(spans_monitors(
            [-400, 10, 600, 800],
            monitors.into_iter(),
            32
        ));
        assert!(!spans_monitors(
            [-400, -100, 600, 800],
            monitors.into_iter(),
            32
        ));
        assert!(!spans_monitors(
            [-400, 10, 600, 800],
            monitors[1..].iter().copied(),
            32
        ));
    }
}
