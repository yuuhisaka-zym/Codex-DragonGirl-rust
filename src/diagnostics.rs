use super::*;
use serde_json::json;
use std::{io::Write, path::Path};
use windows::{
    core::w,
    Win32::{
        Foundation::{COLORREF, LPARAM, POINT, WPARAM},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::*,
    },
};

pub struct Log {
    path: PathBuf,
    pub enabled: bool,
    probe: bool,
    sample: bool,
    stage: usize,
    last: Instant,
    last_error: Option<&'static str>,
    pub feedback_count: u64,
    cover: Option<HWND>,
}

impl Log {
    pub fn new(dir: &Path) -> Self {
        let probe = std::env::args().any(|arg| arg == "--self-test");
        let sample = std::env::args().any(|arg| arg == "--sample");
        let path = dir.join(if probe {
            "probe.jsonl"
        } else if sample {
            "sample.jsonl"
        } else {
            "window.jsonl"
        });
        if probe || sample {
            let _ = fs::write(&path, []);
        }
        Self {
            path,
            enabled: probe,
            probe,
            sample,
            stage: 0,
            last: Instant::now(),
            last_error: None,
            feedback_count: 0,
            cover: None,
        }
    }
    pub fn testing(&self) -> bool {
        self.probe || self.sample
    }
    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
    }
    pub fn error(&mut self, msg: &'static str) {
        if self.last_error != Some(msg) {
            self.write(json!({"error":msg}));
            self.last_error = Some(msg);
        }
    }
    fn write(&self, entry: serde_json::Value) {
        if fs::metadata(&self.path).is_ok_and(|m| m.len() > 2_000_000) {
            let _ = fs::rename(&self.path, self.path.with_extension("previous.jsonl"));
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(file, "{entry}");
        }
    }
}

fn hit([x, y]: [i32; 2]) -> isize {
    unsafe { WindowFromPoint(POINT { x, y }).0 as isize }
}

// A tiny non-activating test window simulates a different app covering the
// host. Its handle lets us distinguish occlusion from a broken hit region.
fn cover_center(pet: HWND) -> Option<HWND> {
    let [x, y, r, b] = rect(pet)?;
    unsafe {
        let cover = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST,
            // WindowFromPoint skips static text controls.
            w!("BUTTON"),
            w!(""),
            WS_POPUP,
            (x + r) / 2 - 4,
            (y + b) / 2 - 4,
            9,
            9,
            None,
            None,
            None,
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(cover, COLORREF(0), 1, LWA_ALPHA);
        show(cover, true);
        Some(cover)
    }
}

fn post_gesture(input: HWND, dx: i32, dy: i32) {
    let Some([x, y, r, b]) = rect(input) else {
        return;
    };
    let dpi = unsafe { GetDpiForWindow(input) }.max(96) as i32;
    let [dx, dy] = [dx, dy].map(|n| (n * dpi + 48).div_euclid(96));
    let coords =
        |du, dv| LPARAM((((b - y) / 2 + dv) << 16 | (((r - x) / 2 + du) & 0xffff)) as isize);
    unsafe {
        let _ = PostMessageW(Some(input), WM_LBUTTONDOWN, WPARAM(1), coords(0, 0));
        let _ = PostMessageW(Some(input), WM_LBUTTONUP, WPARAM(0), coords(dx, dy));
    }
}

impl Desktop {
    fn snapshot(&self) -> serde_json::Value {
        let [x, y, r, b] = rect(self.pet).unwrap_or_default();
        let cursor = native::cursor();
        let local = cursor.map(|[a, b]| [a - x, b - y]);
        let input = self.input.hwnd;
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            let valid = GetWindowRgn(input, region) != RGN_ERROR;
            let inside = |[u, v]: [i32; 2]| valid && PtInRegion(region, u, v).as_bool();
            let center = [(r - x) / 2, (b - y) / 2];
            let middle = hit([x + center[0], y + center[1]]);
            let corner = hit([x + 1, y + 1]);
            // Probe the same opaque lock of hair before and after dragging.
            // A transparent pixel would pass through even with a broken guard.
            let edge = [(r - x) * 251 / 260, (b - y) * 223 / 231];
            let f = GetForegroundWindow();
            let snapshot = json!({
                "ms":self.started.elapsed().as_millis(),"stage":self.log.stage,
                "feedbackCount":self.log.feedback_count,"cover":self.log.cover.map(|w|w.0 as isize),
                "foreground":f.0 as isize,"host":self.follower.target().filter(|_|self.prefs.follow),
                "pet":self.pet.0 as isize,"input":input.0 as isize,"dpi":GetDpiForWindow(self.pet),
                "bounds":[x,y,r,b],"inputBounds":rect(input),
                "visible":native::visible(self.pet),"interactive":native::visible(input),
                "follow":self.prefs.follow,"workArea":Screen::near([x+center[0],y+center[1]]).map(|s|s.area),
                "guard":self.input.guard,"edgeInRegion":inside(edge),"edgeWindow":hit([x+edge[0],y+edge[1]]),
                "cursor":cursor,"local":local,"inRegion":local.map(inside),"cursorWindow":cursor.map(hit),
                "centerInRegion":inside(center),"cornerInRegion":inside([1,1]),
                "centerWindow":middle,"cornerWindow":corner,
                "styles": [GetWindowLongPtrW(self.pet,GWL_EXSTYLE),GetWindowLongPtrW(input,GWL_EXSTYLE)]
            });
            let _ = DeleteObject(region.into());
            snapshot
        }
    }

    // Exercise only this instance. No injected mouse/keyboard input, focus
    // switches or mutations of the Codex host or the Electron pet.
    pub fn diagnose(&mut self) {
        if self.log.sample {
            if self.log.stage == 0 {
                self.log.write(self.snapshot());
                self.log.stage = 1;
            }
            if self.started.elapsed().as_secs() >= 55 {
                self.app.exit(0);
            }
        }
        if !self.log.enabled
            || self.log.last.elapsed()
                < Duration::from_millis(if self.log.probe { 450 } else { 200 })
        {
            return;
        }
        self.log.last = Instant::now();
        self.log.write(self.snapshot());
        if !self.log.probe {
            return;
        }
        match self.log.stage {
            0 => self.action("follow"),
            1 => self.action("show"),
            2 => self.action("reset"),
            3 => post_gesture(self.input.hwnd, 0, 0),
            4 => post_gesture(self.input.hwnd, -60, -50),
            5 => self.action("follow"),
            6 if native::visible(self.pet) => self.log.cover = cover_center(self.pet),
            6 => {}
            7 => {
                if let Some(cover) = self.log.cover.take() {
                    unsafe {
                        let _ = DestroyWindow(cover);
                    }
                }
            }
            8 => self.action("follow"),
            9 | 10 => self.action("top"),
            11 => {
                self.action("follow");
                if native::visible(self.pet) {
                    post_gesture(self.input.hwnd, -60, -50);
                }
            }
            12 => self.action("reset"),
            _ => {
                self.app.exit(0);
                return;
            }
        }
        self.log.stage += 1;
    }
}
