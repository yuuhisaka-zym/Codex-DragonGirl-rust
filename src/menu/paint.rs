//! A top-down premultiplied BGRA surface. GDI handles system fonts and CJK
//! shaping; rounded surfaces, the shadow and the small glyphs share one scale.
use super::popup::Panel;
use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
    },
};

pub(super) struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    font: HFONT,
    pixels: *mut u32,
    width: usize,
    paper: Vec<u32>,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            // Deleting the memory DC deselects its bitmap and font.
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

fn rounded_distance(x: f32, y: f32, width: f32, height: f32, radius: f32) -> f32 {
    let dx = radius - x.min(width - x);
    let dy = radius - y.min(height - y);
    if dx <= 0. || dy <= 0. {
        dx.max(dy) - radius
    } else {
        (dx * dx + dy * dy).sqrt() - radius
    }
}

fn paper(panel: &Panel) -> Vec<u32> {
    let [w, h] = panel.extent();
    let scale = panel.dpi as f32 / 96.;
    let radius = 14.0 * scale;
    let mut out = vec![0xffffffff; (w * h) as usize];
    for y in 0..h {
        let py = (y - panel.pad) as f32 + 0.5;
        for x in 0..w {
            let px = (x - panel.pad) as f32 + 0.5;
            let d = rounded_distance(px, py, panel.width as f32, panel.height as f32, radius);
            if d <= -0.5 {
                continue;
            }
            // The upper edge is lighter and has a shorter falloff than the
            // sides. Use the corner normal to blend the two continuously.
            let up = ((radius - py) / (radius + d.max(0.))).clamp(0., 1.);
            let down = ((py - panel.height as f32 + radius) / (radius + d.max(0.))).clamp(0., 1.);
            let distance = (d - 0.5).max(0.) / scale;
            let opacity = 28. - 16. * up + 9. * down;
            let blur = 4.9 - 1.6 * up + 0.5 * down;
            let shadow = opacity * (-distance / blur).exp() * ((16. - distance) / 4.).clamp(0., 1.);
            let coverage = (0.5 - d).clamp(0., 1.);
            let alpha = (255. * coverage + shadow * (1. - coverage)).round() as u32;
            let color = (255. * coverage).round() as u32;
            out[(y * w + x) as usize] = (alpha << 24) | (color * 0x010101);
        }
    }
    for row in panel.rows.iter().filter(|r| r.separator) {
        let top = panel.pad + (row.top + row.bottom) / 2;
        let left = (top * w + panel.pad) as usize;
        out[left..left + panel.width as usize].fill(0xffd3e3ff);
    }
    out
}

fn blend(bg: u32, fg: u32, coverage: f32) -> u32 {
    let k = (coverage.clamp(0., 1.) * 256.).round() as u32;
    let mix = |mask: u32| ((((fg & mask) * k) + ((bg & mask) * (256 - k))) >> 8) & mask;
    0xff000000 | mix(0x00ff00ff) | mix(0x0000ff00)
}

// Anti-alias the chevrons and check marks even at fractional display scales.
fn stroke(buf: &mut [u32], stride: usize, a: [f32; 2], b: [f32; 2], radius: f32, color: u32) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    for y in (a[1].min(b[1]) - radius - 1.) as usize..=(a[1].max(b[1]) + radius + 1.) as usize {
        for x in (a[0].min(b[0]) - radius - 1.) as usize..=(a[0].max(b[0]) + radius + 1.) as usize {
            let u = x as f32 + 0.5 - a[0];
            let v = y as f32 + 0.5 - a[1];
            let t = ((u * dx + v * dy) / (dx * dx + dy * dy).max(0.001)).clamp(0., 1.);
            let distance = ((u - t * dx).powi(2) + (v - t * dy).powi(2)).sqrt();
            let at = y * stride + x;
            buf[at] = blend(buf[at], color, radius + 0.5 - distance);
        }
    }
}

impl Surface {
    pub(super) fn new(panel: &Panel) -> Result<Self> {
        let [w, h] = panel.extent();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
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
                return Err(Error::from_thread());
            }
            let mut s = Self {
                dc,
                bitmap: HBITMAP::default(),
                font: HFONT::default(),
                pixels: std::ptr::null_mut(),
                width: w as usize,
                paper: paper(panel),
            };
            let mut bits = std::ptr::null_mut();
            s.bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            s.pixels = bits.cast();
            s.font = CreateFontW(
                -panel.px(12),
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
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Microsoft YaHei UI"),
            );
            if s.font.is_invalid()
                || bits.is_null()
                || SelectObject(dc, s.bitmap.into()).is_invalid()
                || SelectObject(dc, s.font.into()).is_invalid()
            {
                return Err(Error::from_thread());
            }
            SetBkMode(dc, TRANSPARENT);
            Ok(s)
        }
    }

    pub(super) fn render(&mut self, panel: &Panel, hot: Option<usize>) {
        let pad = panel.pad;
        let scale = panel.dpi as f32 / 96.;
        let stride = self.width;
        // The DIB belongs to this DC, is used only on the UI thread, and has
        // exactly the same dimensions as the immutable backing surface.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, self.paper.len()) };
        pixels.copy_from_slice(&self.paper);
        if let Some(row) = hot.and_then(|i| panel.rows.get(i)).filter(|r| r.enabled) {
            let margin = panel.px(4);
            let width = panel.width - 2 * margin;
            let height = row.bottom - row.top;
            for y in 0..height {
                for x in 0..width {
                    let d = rounded_distance(
                        x as f32 + 0.5,
                        y as f32 + 0.5,
                        width as f32,
                        height as f32,
                        8. * scale,
                    );
                    let at = (pad + row.top + y) as usize * stride + (pad + margin + x) as usize;
                    pixels[at] = blend(pixels[at], 0xffe8f0fe, 0.5 - d);
                }
            }
        }
        for row in panel.rows.iter().filter(|r| !r.separator) {
            let cy = pad as f32 + (row.top + row.bottom) as f32 * 0.5;
            if row.child.is_some() {
                let cx = (pad + panel.width) as f32 - 28. * scale;
                let color = if row.enabled { 0xff5f6368 } else { 0xffa2a5ab };
                for dir in [-1., 1.] {
                    stroke(
                        pixels,
                        stride,
                        [cx - 1.5 * scale, cy + dir * 3.25 * scale],
                        [cx + 1.75 * scale, cy],
                        0.76 * scale,
                        color,
                    );
                }
            }
            if row.checked {
                let cx = pad as f32 + 17. * scale;
                if row.radio {
                    stroke(pixels, stride, [cx, cy], [cx, cy], 3.1 * scale, 0xff1a73e8);
                } else {
                    let mid = [cx - 1.4 * scale, cy + 3. * scale];
                    stroke(
                        pixels,
                        stride,
                        [cx - 4.6 * scale, cy - 0.2 * scale],
                        mid,
                        0.9 * scale,
                        0xff185abc,
                    );
                    stroke(
                        pixels,
                        stride,
                        mid,
                        [cx + 4.8 * scale, cy - 3.2 * scale],
                        0.9 * scale,
                        0xff185abc,
                    );
                }
            }
        }
        for row in panel.rows.iter().filter(|r| !r.separator) {
            let mut bounds = RECT {
                left: pad + panel.px(if panel.submenu { 31 } else { 20 }),
                right: pad + panel.width - panel.px(if row.child.is_some() { 44 } else { 16 }),
                top: pad + row.top,
                bottom: pad + row.bottom,
            };
            let mut label: Vec<_> = row.text.encode_utf16().collect();
            unsafe {
                SetTextColor(
                    self.dc,
                    COLORREF(if row.enabled { 0x1f1f1f } else { 0x665e59 }),
                );
                DrawTextW(
                    self.dc,
                    &mut label,
                    &mut bounds,
                    DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
        }
        // GDI draws into BGR and can clear the high byte under glyphs. Restore
        // only the opaque text strip, never the translucent corners or shadows.
        unsafe {
            let _ = GdiFlush();
        }
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, self.paper.len()) };
        let inset = panel.px(15);
        for y in pad + panel.px(12)..pad + panel.height - panel.px(12) {
            let left = y as usize * stride + pad as usize;
            for p in &mut pixels[left + inset as usize..left + (panel.width - inset) as usize] {
                *p |= 0xff000000;
            }
        }
    }

    pub(super) fn present(&self, window: HWND, panel: &Panel) -> Result<()> {
        let [x, y] = panel.origin;
        let [cx, cy] = panel.extent();
        let dest = POINT {
            x: x - panel.pad,
            y: y - panel.pad,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                window,
                None,
                Some(&dest),
                Some(&SIZE { cx, cy }),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}
#[test]
fn rendered_surface_has_opaque_text_soft_edges_and_selection() {
    let controls = crate::menu::Controls {
        title: "默认 Codex".into(),
        scale: 0.6,
        ..Default::default()
    };
    let menu = controls.build(true, false, true, false).unwrap();
    for dpi in [96, 120, 144, 192] {
        let panel = Panel::read(menu.0, dpi, false).unwrap();
        let mut s = Surface::new(&panel).unwrap();
        let at = |x, y| {
            ((panel.pad + panel.px(y)) * panel.extent()[0] + panel.pad + panel.px(x)) as usize
        };
        let pixels =
            |s: &Surface| unsafe { std::slice::from_raw_parts(s.pixels, s.paper.len()).to_vec() };
        s.render(&panel, None);
        let normal = pixels(&s);
        assert_eq!(normal[at(120, 8)], 0xffffffff);
        assert!(normal[at(0, 0)] >> 24 < 100);
        assert!((1..90).contains(&(normal[at(120, -3)] >> 24)));
        assert_eq!(normal[at(170, 54)], 0xffffffff);
        let line = panel.pad + (panel.rows[3].top + panel.rows[3].bottom) / 2;
        assert_eq!(
            normal[line as usize * s.width + panel.pad as usize + 1],
            0xffd3e3ff
        );
        s.render(&panel, Some(1));
        let hot = pixels(&s);
        assert_eq!(hot[at(170, 54)], 0xffe8f0fe);
        assert!(normal.iter().zip(&hot).any(|(a, b)| a != b));
        assert!(hot.iter().all(|p| p >> 24 >= p & 255));
        if dpi == 96 && std::env::var_os("DRAGON_MENU_PREVIEW").is_some() {
            let save = |name: &str, data: &[u32]| {
                let bytes: Vec<u8> = data.iter().flat_map(|n| n.to_le_bytes()).collect();
                std::fs::write(format!("target/{name}.bgra"), bytes).unwrap();
            };
            save("menu", &normal);
            s.render(&panel, Some(8));
            save("menu-open", &pixels(&s));
            let sub = Panel::read(panel.rows[8].child.unwrap(), dpi, true).unwrap();
            let mut child = Surface::new(&sub).unwrap();
            child.render(&sub, Some(3));
            save("menu-size", &pixels(&child));
        }
    }
}
