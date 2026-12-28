//! A click-through, non-activating text layer. The host never receives an
//! injected control, and moving it does not allocate a fresh bitmap.
use crate::{
    composer::{Label, Monitor},
    native,
};
use std::path::Path;
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, HWND, POINT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Default)]
pub struct Overlay {
    pub enabled: bool,
    monitor: Monitor,
    layer: Option<Layer>,
    status: Option<&'static str>,
}

impl Overlay {
    pub fn active(&self) -> bool {
        self.enabled || self.status.is_some()
    }

    pub fn sync(&mut self, target: Option<(isize, &Path)>) -> Option<&'static str> {
        if !self.enabled {
            if self.status.is_some() {
                *self = Self::default();
                return Some("disabled");
            }
            return None;
        }
        let label = self.monitor.update(target);
        let mut status = self.monitor.status();
        match (label, target) {
            (Some(label), Some((id, _))) if unsafe { GetForegroundWindow() }.0 as isize == id => {
                if self.layer.is_none() {
                    self.layer = Layer::new();
                }
                if let Some(layer) = &mut self.layer {
                    if !layer.place(HWND(id as _), &label) {
                        status = "waiting-space";
                        native::show(layer.hwnd, false);
                    }
                } else {
                    status = "unavailable";
                }
            }
            _ => {
                if let Some(layer) = &self.layer {
                    native::show(layer.hwnd, false);
                }
                if target.is_none() {
                    status = "waiting-host";
                }
            }
        }
        (self.status.replace(status) != Some(status)).then_some(status)
    }
}

struct Layer {
    hwnd: HWND,
    cached: Option<(Label, [i32; 2])>,
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn origin(label: &Label, [width, height]: [i32; 2]) -> [i32; 2] {
    [label.right - width, label.center_y - height / 2]
}

impl Layer {
    fn new() -> Option<Self> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .ok()?
        };
        Some(Self { hwnd, cached: None })
    }

    fn place(&mut self, host: HWND, label: &Label) -> bool {
        if let Some((previous, size)) = &mut self.cached {
            previous.right = label.right;
            previous.center_y = label.center_y;
            if previous != label {
                self.cached = None;
            } else if !native::position(self.hwnd, origin(label, *size), *size) {
                return false;
            }
        }
        if self.cached.is_none() {
            let size = [label.width, label.height];
            if !native::position(self.hwnd, origin(label, size), size) {
                return false;
            }
            // Windows can enforce a larger minimum than requested. Keep the
            // extra pixels transparent and anchor using the actual dimensions.
            let Some([l, t, r, b]) = native::rect(self.hwnd) else {
                return false;
            };
            let actual = [r - l, b - t];
            if !paint(self.hwnd, label, actual) {
                return false;
            }
            self.cached = Some((label.clone(), actual));
        }
        if !native::visible(self.hwnd) {
            native::stack_above(self.hwnd, host);
        }
        true
    }
}

#[derive(Default)]
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    font: HFONT,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            // Deleting the memory DC first deselects its bitmap and font.
            let _ = DeleteDC(self.dc);
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
        }
    }
}

fn paint(window: HWND, label: &Label, size: [i32; 2]) -> bool {
    let [cx, cy] = size;
    if !(1..=4096).contains(&cx) || !(1..=512).contains(&cy) {
        return false;
    }
    let [x, y] = origin(label, size);
    let text: Vec<_> = label.text.encode_utf16().collect();
    let pad = (3. * label.scale).ceil() as i32;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: cx,
            biHeight: -cy,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return false;
        }
        let mut canvas = Canvas {
            dc,
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            return false;
        };
        canvas.bitmap = bitmap;
        if bits.is_null() || SelectObject(dc, bitmap.into()).is_invalid() {
            return false;
        }
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (cx * cy) as usize);
        pixels.fill(0);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xffffff));
        for points in (9..=12).rev() {
            let font = CreateFontW(
                -(points as f64 * label.scale).round() as i32,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Microsoft YaHei UI"),
            );
            if font.is_invalid() {
                return false;
            }
            if SelectObject(dc, font.into()).is_invalid() {
                let _ = DeleteObject(font.into());
                return false;
            }
            if !canvas.font.is_invalid() {
                let _ = DeleteObject(canvas.font.into());
            }
            canvas.font = font;
            let mut extent = SIZE::default();
            if !GetTextExtentPoint32W(dc, &text, &mut extent).as_bool() {
                return false;
            }
            if extent.cx + pad * 2 > label.width.min(cx) || extent.cy > label.height.min(cy) {
                continue;
            }
            if !TextOutW(dc, cx - pad - extent.cx, (cy - extent.cy) / 2, &text).as_bool()
                || !GdiFlush().as_bool()
            {
                return false;
            }
            // Convert the grayscale glyph mask to premultiplied BGRA.
            let (rg, b) = if label.dark { (189, 196) } else { (103, 109) };
            for pixel in pixels {
                let a = *pixel & 255;
                *pixel = (a << 24) | ((rg * a / 255) * 0x010100) | (b * a / 255);
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            return UpdateLayeredWindow(
                window,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx, cy }),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok();
        }
    }
    false
}

#[test]
fn minimum_window_padding_preserves_toolbar_alignment() {
    let label = Label {
        text: "本轮 128.7K · 缓存 87.2%".into(),
        right: -80,
        center_y: 600,
        width: 220,
        height: 28,
        scale: 1.,
        dark: false,
    };
    for size in [[220, 28], [320, 56], [440, 75]] {
        let [x, y] = origin(&label, size);
        assert_eq!(x + size[0], label.right);
        assert_eq!(y + size[1] / 2, label.center_y);
    }
}

#[test]
fn native_layer_is_click_through_and_renders_both_themes() {
    let layer = Layer::new().unwrap();
    let style = unsafe { GetWindowLongPtrW(layer.hwnd, GWL_EXSTYLE) } as u32;
    for flag in [
        WS_EX_NOACTIVATE,
        WS_EX_TRANSPARENT,
        WS_EX_TOOLWINDOW,
        WS_EX_LAYERED,
    ] {
        assert_ne!(style & flag.0, 0);
    }
    for dark in [true, false] {
        let mut label = Label {
            text: "本轮 128.7K · 缓存 87.2%".into(),
            right: 480,
            center_y: 310,
            width: 220,
            height: 28,
            scale: 1.,
            dark,
        };
        assert!(paint(layer.hwnd, &label, [320, 56]));
        assert_eq!(native::rect(layer.hwnd), Some([160, 282, 480, 338]));
        label.width = 65;
        assert!(!paint(layer.hwnd, &label, [320, 56]));
    }
}
