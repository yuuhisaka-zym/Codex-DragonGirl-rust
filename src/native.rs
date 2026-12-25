use std::cell::RefCell;
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::{ClientToScreen, GetStockObject, BLACK_BRUSH, HBRUSH},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetSystemMetricsForDpi, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

use crate::{
    geometry::{Mask, Screen},
    Desktop,
};

// All HWND operations and the timer execute on the Tauri UI thread. Win32 can
// re-enter the procedure during SetWindowPos and nested tray menu loops.
thread_local! {
    static DESKTOP: RefCell<Option<Desktop>> = const { RefCell::new(None) };
}

pub fn install(desktop: Desktop) {
    DESKTOP.with(|cell| cell.replace(Some(desktop)));
}

pub fn edit(f: impl FnOnce(&mut Desktop)) {
    DESKTOP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(desktop) = guard.as_mut() {
                f(desktop);
            }
        }
    });
}

pub fn cursor() -> Option<[i32; 2]> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some([p.x, p.y])
}

pub fn primary_pressed() -> bool {
    unsafe {
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(button.0 as i32) < 0
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        crate::menu::TRAY_MENU => {
            crate::menu::popup([w.0 as i32, l.0 as i32], true);
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let mut point = POINT {
                x: l.0 as i16 as i32,
                y: (l.0 >> 16) as i16 as i32,
            };
            if ClientToScreen(hwnd, &mut point).as_bool() {
                crate::menu::popup([point.x, point.y], false);
            }
            return LRESULT(0);
        }
        WM_POWERBROADCAST => {
            edit(|d| {
                if w.0 == 4 {
                    d.cancel();
                    d.service.notify("suspend", serde_json::json!({}));
                }
                if w.0 == 18 {
                    d.service.notify("resume", serde_json::json!({}));
                    d.refresh();
                }
            });
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            // Preserve the coordinates of queued clicks, even if the mouse
            // has already moved before the UI thread handles this message.
            let mut point = POINT {
                x: l.0 as i16 as i32,
                y: (l.0 >> 16) as i16 as i32,
            };
            if ClientToScreen(hwnd, &mut point).as_bool() {
                edit(|d| {
                    if !d.controls.tracking {
                        d.pointer([point.x, point.y], msg == WM_LBUTTONDOWN);
                    }
                });
            }
            return LRESULT(0);
        }
        WM_CANCELMODE => edit(|d| d.cancel()),
        WM_TIMER if w.0 == 1 => {
            edit(|d| d.tick());
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => edit(|d| {
            d.refresh();
            crate::dashboard_fit::schedule(&d.app);
        }),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

pub fn rect(hwnd: HWND) -> Option<[i32; 4]> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some([r.left, r.top, r.right, r.bottom])
}

pub fn visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

pub fn show(hwnd: HWND, value: bool) {
    if visible(hwnd) != value {
        unsafe {
            let _ = ShowWindow(hwnd, if value { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

pub fn topmost(hwnd: HWND, value: bool) {
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if current != value {
            let _ = SetWindowPos(
                hwnd,
                Some(if value { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
            );
        }
    }
}

pub fn position(hwnd: HWND, [x, y]: [i32; 2], [width, height]: [i32; 2]) -> bool {
    if rect(hwnd) == Some([x, y, x + width, y + height]) {
        return true;
    }
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        )
        .is_ok()
    }
}

fn client_right(hwnd: HWND) -> Option<i32> {
    let mut area = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut area).ok()?;
        let mut point = POINT {
            x: area.right,
            y: 0,
        };
        ClientToScreen(hwnd, &mut point)
            .as_bool()
            .then_some(point.x)
    }
}

// Include the non-client resize border when the pet is flush against the
// outer frame. Both the client edge and the pet rectangle are physical pixels.
fn overlap(right: i32, edge: i32, width: i32) -> i32 {
    let delta = right - edge;
    if delta > width {
        0
    } else {
        (width + delta).max(0)
    }
}

fn scrollbar_guard(frame: [i32; 4], host: Option<(isize, [i32; 4])>, screen: Screen) -> i32 {
    let [l, _, r, _] = frame;
    let edge = host
        .map(|(id, bounds)| {
            client_right(HWND(id as _))
                .unwrap_or(bounds[2])
                .min(bounds[2])
        })
        .unwrap_or(screen.area[2])
        .min(screen.area[2]);
    let width = unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, screen.dpi) };
    overlap(r, edge, width).min((r - l) / 2)
}

pub fn hit_window(
    owner: HWND,
    name: windows::core::PCWSTR,
    callback: WNDPROC,
) -> windows::core::Result<HWND> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpszClassName: name,
            hInstance: instance,
            lpfnWndProc: callback,
            hCursor: LoadCursorW(None, IDC_HAND)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        // Alpha zero would make Windows ignore the input surface entirely.
        if let Err(error) = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA) {
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
        Ok(hwnd)
    }
}

// Each transparent page and hit surface must travel as one group. Without
// this step, a hidden or covered ellipse can still swallow another app's click.
pub fn stack_above(hwnd: HWND, owner: HWND) {
    unsafe {
        let floating = GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        topmost(hwnd, floating);
        show(hwnd, true);
        let above = GetWindow(owner, GW_HWNDPREV).unwrap_or(HWND_TOP);
        if above == hwnd {
            return;
        }
        let anchor = if !floating
            && above != HWND_TOP
            && GetWindowLongPtrW(above, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
        {
            HWND_TOP
        } else {
            above
        };
        let _ = SetWindowPos(
            hwnd,
            Some(anchor),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
        );
    }
}

// An owned, nearly invisible hit surface receives only pixels in the alpha
// region. The WebView itself always passes mouse events through, including
// its child HWNDs. No global hooks are installed.
pub struct Surface {
    pub hwnd: HWND,
    size: [i32; 2],
    pub guard: i32,
    period: u32,
}

impl Surface {
    pub fn invalidate(&mut self) {
        self.size = [0, 0];
    }

    pub fn new(owner: HWND) -> windows::core::Result<Self> {
        unsafe {
            let flags = GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32;
            let flags = (flags
                | WS_EX_NOACTIVATE.0
                | WS_EX_LAYERED.0
                | WS_EX_TRANSPARENT.0
                | WS_EX_TOOLWINDOW.0)
                & !WS_EX_APPWINDOW.0;
            SetWindowLongPtrW(owner, GWL_EXSTYLE, flags as isize);
            let hwnd = hit_window(owner, w!("DragonGirlRustInput"), Some(procedure))?;
            Ok(Self {
                hwnd,
                size: [0, 0],
                guard: 0,
                period: 0,
            })
        }
    }

    pub fn interval(&mut self, ms: u32) {
        if self.period != ms {
            unsafe {
                SetTimer(Some(self.hwnd), 1, ms, None);
            }
            self.period = ms;
        }
    }

    pub fn sync(
        &mut self,
        owner: HWND,
        mask: &Mask,
        host: Option<(isize, [i32; 4])>,
        screen: Screen,
    ) -> Result<(), &'static str> {
        let [l, t, r, b] = rect(owner).ok_or("无法读取立绘位置")?;
        let size = [r - l, b - t];
        let guard = scrollbar_guard([l, t, r, b], host, screen);
        if self.size != size || self.guard != guard {
            show(self.hwnd, false);
            mask.install(self.hwnd, size, guard)?;
            self.size = size;
            self.guard = guard;
        }
        if !position(self.hwnd, [l, t], size) {
            return Err("无法对齐命中区域");
        }
        stack_above(self.hwnd, owner);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::overlap;

    #[test]
    fn only_protect_covered_scrollbar_pixels() {
        assert_eq!(overlap(1280, 1280, 17), 17);
        assert_eq!(overlap(1280, 1272, 17), 25);
        assert_eq!(overlap(1270, 1280, 17), 7);
        assert_eq!(overlap(1220, 1280, 17), 0);
        assert_eq!(overlap(-320, -320, 26), 26);
    }
}
