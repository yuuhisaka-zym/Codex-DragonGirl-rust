//! The transparent WebView never receives focus. Its owned, non-activating
//! input window covers just the painted ellipse, excluding both thought dots.
use crate::{native, Desktop};
use serde_json::json;
use tauri::Emitter;
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{ClientToScreen, CreateEllipticRgn, DeleteObject, SetWindowRgn},
        UI::{
            Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
};

pub struct BubbleInput {
    pub hwnd: HWND,
    region: Option<[i32; 4]>,
    pressed: Option<(u64, String)>,
}

impl BubbleInput {
    pub fn new(owner: HWND) -> windows::core::Result<Self> {
        let hwnd = native::hit_window(owner, w!("DragonGirlRustBubbleInput"), Some(procedure))?;
        Ok(Self {
            hwnd,
            region: None,
            pressed: None,
        })
    }

    fn cancel(&mut self) {
        self.pressed = None;
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
    }

    pub fn hide(&mut self) {
        self.cancel();
        native::show(self.hwnd, false);
    }

    pub fn sync(&mut self, owner: HWND, pos: [i32; 2], size: [i32; 2], ellipse: [i32; 4]) -> bool {
        if self.region != Some(ellipse) {
            self.hide();
            let [l, t, r, b] = ellipse;
            unsafe {
                let region = CreateEllipticRgn(l, t, r, b);
                if region.is_invalid() {
                    return false;
                }
                if SetWindowRgn(self.hwnd, Some(region), true) == 0 {
                    let _ = DeleteObject(region.into());
                    return false;
                }
            }
            self.region = Some(ellipse);
        }
        if !native::position(self.hwnd, pos, size) {
            self.hide();
            return false;
        }
        native::stack_above(self.hwnd, owner);
        true
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL | WM_CANCELMODE | WM_CAPTURECHANGED => {
            native::edit(|d| handle(d, hwnd, msg, w, l));
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

fn handle(d: &mut Desktop, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
    let Some(input) = d.bubble_input.as_mut().filter(|i| i.hwnd == hwnd) else {
        return;
    };
    if matches!(msg, WM_CANCELMODE | WM_CAPTURECHANGED) {
        input.cancel();
        return;
    }
    let Some(model) = d.balloon.as_ref().filter(|_| native::visible(hwnd)) else {
        return;
    };
    // Timer updates can replace a revision between down and up. Only a change
    // of the open bubble or its kind should invalidate that click.
    let id = model.content["showId"].as_u64().unwrap_or_default();
    let kind = model.content["kind"].as_str().unwrap_or_default();
    let event = match msg {
        WM_LBUTTONDOWN => {
            input.pressed = Some((id, kind.to_owned()));
            unsafe {
                let _ = SetCapture(hwnd);
            }
            return;
        }
        WM_LBUTTONUP => {
            let press = input.pressed.take();
            unsafe {
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
                let mut at = POINT {
                    x: l.0 as i16 as i32,
                    y: (l.0 >> 16) as i16 as i32,
                };
                if !ClientToScreen(hwnd, &mut at).as_bool() || WindowFromPoint(at) != hwnd {
                    return;
                }
            }
            if !press.is_some_and(|(start, k)| start == id && k == kind) {
                return;
            }
            json!({"action":"advance","showId":id,"kind":kind})
        }
        WM_MOUSEWHEEL => {
            json!({"action":"scroll","showId":id,"kind":kind,"delta":(w.0>>16) as i16})
        }
        _ => return,
    };
    let _ = d.app.emit_to("bubble", "bubble-input", event);
}
