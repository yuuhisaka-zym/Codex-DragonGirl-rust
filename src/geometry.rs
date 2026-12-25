use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::*,
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};

pub struct Mask {
    pub width: i32,
    pub height: i32,
    rows: Vec<Vec<(i32, i32)>>,
}

impl Mask {
    pub fn parse(width: i32, height: i32, mask: &str) -> Result<Self, &'static str> {
        if !(1..=1024).contains(&width)
            || !(1..=1024).contains(&height)
            || mask.len() != (width * height) as usize
            || mask.bytes().any(|b| !matches!(b, b'0' | b'1'))
            || !mask.contains('1')
        {
            return Err("无效的立绘命中区域");
        }
        let mut rows = Vec::new();
        for row in mask.as_bytes().chunks_exact(width as usize) {
            let mut start = None;
            let mut runs = Vec::new();
            for (x, pixel) in row.iter().copied().chain(std::iter::once(b'0')).enumerate() {
                match (pixel, start) {
                    (b'1', None) => start = Some(x as i32),
                    (b'0', Some(left)) => {
                        runs.push((left, x as i32));
                        start = None;
                    }
                    _ => {}
                }
            }
            rows.push(runs);
        }
        Ok(Self {
            width,
            height,
            rows,
        })
    }

    pub fn size(&self, dpi: u32) -> [i32; 2] {
        [self.width, self.height].map(|v| scale(v, dpi as i32, 96))
    }

    // Logical coordinates match the portrait canvas, before DPI scaling.
    pub fn opaque_at(&self, x: i32, y: i32) -> bool {
        self.rows
            .get(y as usize)
            .is_some_and(|row| row.iter().any(|&(left, right)| left <= x && x < right))
    }

    // Scale both endpoints identically so adjacent rows never leave a 1px gap.
    fn runs(&self, [w, h]: [i32; 2]) -> impl Iterator<Item = [i32; 4]> + '_ {
        self.rows.iter().enumerate().flat_map(move |(y, row)| {
            let top = scale(y as i32, h, self.height);
            let bottom = scale(y as i32 + 1, h, self.height);
            row.iter().map(move |&(l, r)| {
                [
                    scale(l, w, self.width),
                    top,
                    scale(r, w, self.width),
                    bottom,
                ]
            })
        })
    }

    pub fn install(
        &self,
        hwnd: windows::Win32::Foundation::HWND,
        size: [i32; 2],
        guard: i32,
    ) -> Result<(), &'static str> {
        // Only rebuilt on size changes. SetWindowRgn takes ownership on success.
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            if region.is_invalid() {
                return Err("无法创建窗口区域");
            }
            let limit = size[0] - guard;
            let ok = self
                .runs(size)
                .filter(|run| run[0] < limit)
                .all(|[l, t, r, b]| {
                    let line = CreateRectRgn(l, t, r.min(limit), b);
                    if line.is_invalid() {
                        return false;
                    }
                    let result = CombineRgn(Some(region), Some(region), Some(line), RGN_OR);
                    let _ = DeleteObject(line.into());
                    result != RGN_ERROR
                });
            if !ok || SetWindowRgn(hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
                return Err("无法设置窗口区域");
            }
        }
        Ok(())
    }
}

fn scale(value: i32, to: i32, from: i32) -> i32 {
    // Match Math.round for negative offsets as well as positive sizes.
    (value as i64 * to as i64 + from as i64 / 2).div_euclid(from as i64) as i32
}

// Keep the user's relative desktop position when resolution, DPI or the
// taskbar changes. Legacy preferences with only an absolute point still work.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    pub origin: [i32; 2],
    ratio: [f64; 2],
}

#[derive(Clone, Copy)]
pub struct Screen {
    pub area: [i32; 4],
    pub dpi: u32,
}

impl Screen {
    // The shared layout code works in logical pixels with the character at (0, 0).
    // Only scale differences, never the absolute origin of a secondary display.
    pub fn relative_work_area(&self, [x, y]: [i32; 2]) -> [i32; 4] {
        let [l, t, r, b] = self.area;
        [l - x, t - y, r - l, b - t].map(|v| scale(v, 96, self.dpi as i32))
    }

    pub fn bubble_frame(
        &self,
        [x, y]: [i32; 2],
        offset: [i32; 2],
        size: [i32; 2],
    ) -> ([i32; 2], [i32; 2]) {
        let physical = |v| scale(v, self.dpi as i32, 96);
        let [dx, dy] = offset.map(physical);
        let size = size.map(physical);
        (self.fit([x + dx, y + dy], size), size)
    }

    pub fn near([x, y]: [i32; 2]) -> Option<Self> {
        let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
        Self::from_monitor(monitor)
    }

    pub fn from_monitor(monitor: HMONITOR) -> Option<Self> {
        if monitor.is_invalid() {
            return None;
        }
        unsafe {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
            let RECT {
                left,
                top,
                right,
                bottom,
            } = info.rcWork;
            let (mut dx, mut dy) = (96, 96);
            let dpi = match GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) {
                Ok(_) if dx > 0 => dx,
                _ => 96,
            };
            Some(Self {
                area: [left, top, right, bottom],
                dpi,
            })
        }
    }

    pub fn fit(&self, [x, y]: [i32; 2], [w, h]: [i32; 2]) -> [i32; 2] {
        let [l, t, r, b] = self.area;
        [x.clamp(l, (r - w).max(l)), y.clamp(t, (b - h).max(t))]
    }

    fn span(&self, size: [i32; 2], axis: usize) -> i32 {
        (self.area[axis + 2] - self.area[axis] - size[axis]).max(0)
    }

    pub fn capture(&self, at: [i32; 2], size: [i32; 2]) -> Placement {
        let at = self.fit(at, size);
        Placement {
            origin: [self.area[0], self.area[1]],
            ratio: std::array::from_fn(|i| {
                let room = self.span(size, i);
                if room > 0 {
                    f64::from(at[i] - self.area[i]) / f64::from(room)
                } else {
                    0.5
                }
            }),
        }
    }

    pub fn restore(&self, placement: Placement, size: [i32; 2]) -> [i32; 2] {
        std::array::from_fn(|i| {
            self.area[i]
                + (f64::from(self.span(size, i)) * placement.ratio[i].clamp(0., 1.)).round() as i32
        })
    }

    pub fn home(&self, size: [i32; 2]) -> [i32; 2] {
        self.fit([self.area[2], self.area[3]], size)
    }

    // Match resizeCharacter in the original renderer: keep the feet in place,
    // retain the snapped edge, otherwise grow around the horizontal centre.
    pub fn resize(&self, [l, _, r, b]: [i32; 4], [w, h]: [i32; 2]) -> [i32; 2] {
        let x = if l == self.area[0] {
            l
        } else if r == self.area[2] {
            r - w
        } else {
            (l + r - w + 1).div_euclid(2)
        };
        self.fit([x, b - h], [w, h])
    }
    // Use the monitor under the release point, even when most of the grabbed
    // window is still on the old monitor. Constrain before applying magnets.
    pub fn drop_frame(&self, [x, y, r, b]: [i32; 4], snap: bool) -> [i32; 4] {
        let size @ [w, h] = [r - x, b - y];
        let [l, t] = self.fit([x, y], size);
        let [l, t] = if snap {
            self.snap([l, t, l + w, t + h])
        } else {
            [l, t]
        };
        [l, t, l + w, t + h]
    }

    fn snap(&self, frame: [i32; 4]) -> [i32; 2] {
        let threshold = scale(28, self.dpi as i32, 96) as u32;
        std::array::from_fn(|i| {
            if frame[i].abs_diff(self.area[i]) <= threshold {
                self.area[i]
            } else if frame[i + 2].abs_diff(self.area[i + 2]) <= threshold {
                self.area[i + 2] - (frame[i + 2] - frame[i])
            } else {
                frame[i]
            }
        })
    }
}

pub struct Press {
    pub down: [i32; 2],
    pub grab: [i32; 2],
    pub dpi: u32,
    pub dragging: bool,
}

impl Press {
    pub fn new(down: [i32; 2], [x, y]: [i32; 2], dpi: u32) -> Self {
        Self {
            down,
            grab: [down[0] - x, down[1] - y],
            dpi,
            dragging: false,
        }
    }

    pub fn motion(&mut self, point: [i32; 2], dpi: u32) -> Option<[i32; 2]> {
        // Match DragGesture: a move of exactly five logical pixels is still
        // a click. Avoid per-axis rounding for diagonal and fractional DPI.
        let distance = f64::from(point[0].abs_diff(self.down[0]))
            .hypot(f64::from(point[1].abs_diff(self.down[1])));
        self.dragging |= distance * 96. > 5. * f64::from(self.dpi);
        self.dragging.then(|| {
            std::array::from_fn(|i| point[i] - scale(self.grab[i], dpi as i32, self.dpi as i32))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_bad_mask() {
        for mask in ["", "1", "00", "10x", "1x", "100"] {
            assert!(Mask::parse(2, 1, mask).is_err());
        }
        assert!(Mask::parse(i32::MAX, 2, "11").is_err());
    }
    #[test]
    fn logical_mask_lookup_excludes_holes_and_outside_pixels() {
        let mask = Mask::parse(4, 2, "10110110").unwrap();
        assert_eq!(
            [-1, 0, 1, 2, 3, 4].map(|x| mask.opaque_at(x, 0)),
            [false, true, false, true, true, false]
        );
        assert_eq!(
            [-1, 0, 1, 2].map(|y| mask.opaque_at(1, y)),
            [false, false, true, false]
        );
    }

    #[test]
    fn keep_holes_and_right_edge() {
        let mask = Mask::parse(4, 2, "10110110").unwrap();
        assert_eq!(
            mask.runs([4, 2]).collect::<Vec<_>>(),
            [[0, 0, 1, 1], [2, 0, 4, 1], [1, 1, 3, 2]]
        );
        assert_eq!(
            mask.runs([6, 3]).collect::<Vec<_>>(),
            [[0, 0, 2, 2], [3, 0, 6, 2], [2, 2, 5, 3]]
        );
    }
    #[test]
    fn resizing_holds_bottom_and_snapped_edges_on_secondary_display() {
        let s = Screen {
            area: [-1920, 0, 0, 1080],
            dpi: 96,
        };
        assert_eq!(s.resize([-260, 849, 0, 1080], [130, 116]), [-130, 964]);
        assert_eq!(
            s.resize([-1920, 849, -1660, 1080], [390, 347]),
            [-1920, 733]
        );
        assert_eq!(s.resize([-930, 300, -670, 531], [195, 173]), [-897, 358]);
        assert_eq!(s.resize([-140, 0, -10, 116], [390, 347]), [-390, 0]);
    }
    #[test]
    fn desktop_bounds() {
        let s = Screen {
            area: [-1920, -20, 0, 1020],
            dpi: 120,
        };
        assert_eq!(s.fit([2400, 2300], [325, 289]), [-325, 731]);
        assert_eq!(s.fit([-2500, -300], [325, 289]), [-1920, -20]);
        assert_eq!(s.fit([0, 0], [2000, 1200]), [-1920, -20]);
        assert_eq!(s.home([325, 289]), [-325, 731]);
        assert_eq!(s.snap([-335, 715, -10, 1004]), [-325, 731]);
    }
    #[test]
    fn bubble_offsets_keep_their_sign_on_a_scaled_secondary_screen() {
        let s = Screen {
            area: [-2400, -135, 0, 1215],
            dpi: 120,
        };
        let pet = [-195, 1041];
        assert_eq!(s.relative_work_area(pet), [-1764, -941, 1920, 1080]);
        assert_eq!(
            s.bubble_frame(pet, [-184, -131], [203, 171]),
            ([-425, 877], [254, 214])
        );
        assert_eq!(
            s.bubble_frame([-2400, -135], [137, 99], [203, 171]),
            ([-2229, -11], [254, 214])
        );
        assert_eq!(
            s.bubble_frame(pet, [137, 99], [203, 171]),
            ([-254, 1001], [254, 214])
        );
    }
    #[test]
    fn desktop_anchors_survive_dpi_and_work_area_changes() {
        let old = Screen {
            area: [-1920, 0, 0, 1040],
            dpi: 96,
        };
        let new = Screen {
            area: [-2560, 60, 0, 1440],
            dpi: 144,
        };
        let corner = old.capture([-172, 890], [172, 150]);
        assert_eq!(new.restore(corner, [258, 225]), [-258, 1215]);
        let mid = old.capture([-1060, 220], [200, 160]);
        assert_eq!(new.restore(mid, [300, 240]), [-1430, 345]);
        assert_eq!(old.restore(mid, [200, 160]), [-1060, 220]);
    }

    #[test]
    fn release_chooses_grabbed_monitor_and_respects_snap_preference() {
        let screen = Screen {
            area: [0, -50, 1920, 1040],
            dpi: 144,
        };
        let crossing = [-220, -16, 40, 215];
        assert_eq!(screen.drop_frame(crossing, false), [0, -16, 260, 215]);
        assert_eq!(screen.drop_frame(crossing, true), [0, -50, 260, 181]);
        assert_eq!(
            screen.drop_frame([1700, 840, 1960, 1071], false),
            [1660, 809, 1920, 1040]
        );
    }

    #[test]
    fn diagonal_threshold_matches_the_original_at_fractional_dpi() {
        let mut p = Press::new([50, 70], [30, 40], 96);
        assert_eq!(p.motion([55, 70], 96), None);
        assert_eq!(p.motion([53, 74], 96), None);
        assert_eq!(p.motion([54, 74], 96), Some([34, 44]));
        let mut scaled = Press::new([0, 0], [0, 0], 120);
        assert_eq!(scaled.motion([6, 1], 120), None);
        assert_eq!(scaled.motion([6, 2], 120), Some([6, 2]));
    }

    #[test]
    fn click_threshold_and_cross_dpi_drag() {
        let mut p = Press::new([50, 70], [30, 40], 96);
        assert_eq!(p.motion([53, 68], 96), None);
        assert_eq!(p.motion([-100, 240], 144), Some([-130, 195]));
        assert_eq!(p.motion([50, 70], 96), Some([30, 40]));
        assert!(p.dragging);
    }
}
