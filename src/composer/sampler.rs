//! PrintWindow can wait indefinitely on a hung Chromium window. Use an
//! independently stoppable instance of this EXE, never a desktop capture.
//! Keep the bitmap, luminance samples and template matcher in that process.
use super::anchor::{Anchor, Detector};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        Gdi::*,
    },
    Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
    System::Threading::CREATE_NO_WINDOW,
    UI::{
        HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::*,
    },
};

const ARG: &str = "--composer-sample";
const DEADLINE: Duration = Duration::from_secs(3);

#[derive(Serialize, Deserialize)]
pub(super) struct Frame {
    pub width: i32,
    pub height: i32,
    pub anchor: Option<Anchor>,
}

pub(super) struct Sampler {
    child: Child,
    frames: mpsc::Receiver<Frame>,
}

impl Drop for Sampler {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Sampler {
    pub fn start(id: isize) -> Option<Self> {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(id as _), Some(&mut pid)) };
        if pid == 0 || !crate::follow::is_host_process(pid) {
            return None;
        }
        let (tx, frames) = mpsc::sync_channel(1);
        let child = Command::new(std::env::current_exe().ok()?)
            .args([ARG, &pid.to_string(), &id.to_string()])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut client = Self { child, frames };
        let out = client.child.stdout.take()?;
        std::thread::Builder::new()
            .name("composer-pipe".into())
            .spawn(move || {
                let mut pipe = BufReader::new(out);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    if !matches!(
                        pipe.by_ref().take(512).read_until(b'\n', &mut line),
                        Ok(1..=511)
                    ) {
                        break;
                    }
                    let Ok(frame) = serde_json::from_slice(&line) else {
                        break;
                    };
                    if tx.send(frame).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(client)
    }

    pub fn frame(&mut self, active: impl Fn() -> bool) -> Option<Frame> {
        if !active() {
            return None;
        }
        self.child.stdin.as_mut()?.write_all(b"F").ok()?;
        let start = Instant::now();
        while start.elapsed() < DEADLINE && active() {
            match self.frames.recv_timeout(Duration::from_millis(50)) {
                Ok(frame) => return Some(frame),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        None
    }
}

// Caller invokes this before Tauri, the startup watcher or any settings IO.
// An invalid helper request must not fall through to a normal app launch.
pub(crate) fn run_sampler() -> bool {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    let mut number = || args.next().and_then(|s| s.into_string().ok());
    if let (Some(pid), Some(id)) = (
        number().and_then(|s| s.parse::<u32>().ok()),
        number().and_then(|s| s.parse::<isize>().ok()),
    ) {
        if pid != 0 && id != 0 && crate::follow::is_host_process(pid) {
            let _ = serve(pid, HWND(id as _));
        }
    }
    true
}

fn dimensions(width: i32, height: i32) -> bool {
    (400..=8192).contains(&width) && (300..=8192).contains(&height) && width * height <= 16_777_216
}

fn bounds(pid: u32, hwnd: HWND) -> Option<(i32, i32)> {
    let mut owner = 0;
    let mut cloaked = 0u32;
    let mut class = [0u16; 128];
    unsafe {
        let count = GetClassNameW(hwnd, &mut class) as usize;
        if count == 0
            || GetForegroundWindow() != hwnd
            || GetWindowThreadProcessId(hwnd, Some(&mut owner)) == 0
            || owner != pid
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || !IsWindowEnabled(hwnd).as_bool()
            || GetWindow(hwnd, GW_OWNER).is_ok_and(|parent| IsWindowVisible(parent).as_bool())
            || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
            || matches!(
                String::from_utf16_lossy(&class[..count]).as_str(),
                "#32770" | "#32768"
            )
        {
            return None;
        }
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).ok()?;
    }
    let [x, y, right, bottom] = crate::native::rect(hwnd)?;
    let (w, h) = (right.checked_sub(x)?, bottom.checked_sub(y)?);
    (cloaked == 0 && dimensions(w, h)).then_some((w, h))
}

struct Surface {
    size: (i32, i32),
    dc: HDC,
    bitmap: HBITMAP,
    pixels: *mut u8,
    band: Vec<u8>,
    detector: Detector,
}

impl Drop for Surface {
    fn drop(&mut self) {
        // Destroy the memory DC first to deselect the DIB before deleting it.
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

impl Surface {
    fn create((w, h): (i32, i32)) -> Option<Self> {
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
        let mut pixels = std::ptr::null_mut();
        let bitmap =
            unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0).ok()? };
        let surface = Self {
            size: (w, h),
            dc: unsafe { CreateCompatibleDC(None) },
            bitmap,
            pixels: pixels.cast(),
            band: vec![0; (w * h.min(330)) as usize],
            detector: Detector::default(),
        };
        if pixels.is_null()
            || surface.dc.is_invalid()
            || unsafe { SelectObject(surface.dc, bitmap.into()) }.is_invalid()
        {
            return None;
        }
        Some(surface)
    }

    fn measure(&mut self, pid: u32, hwnd: HWND) -> Option<Frame> {
        const RENDER_FULL_CONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
        unsafe {
            PrintWindow(hwnd, self.dc, RENDER_FULL_CONTENT).ok().ok()?;
            GdiFlush().ok().ok()?;
        }
        let (width, height) = bounds(pid, hwnd)?;
        let mut frame = Frame {
            width,
            height,
            anchor: None,
        };
        if (width, height) == self.size {
            // 32-bit top-down DIB has no extra row padding. Dimensions are
            // capped before allocation. The bytes never outlive the DC.
            let skip = (width * height) as usize - self.band.len();
            let image = unsafe {
                std::slice::from_raw_parts(self.pixels.add(skip * 4), self.band.len() * 4)
            };
            for (gray, px) in self.band.iter_mut().zip(image.as_chunks::<4>().0) {
                *gray = ((px[2] as u16 * 54 + px[1] as u16 * 183 + px[0] as u16 * 19) >> 8) as u8;
            }
            frame.anchor = self.detector.find(&self.band, width, height);
        }
        Some(frame)
    }
}

fn serve(pid: u32, hwnd: HWND) -> Option<()> {
    unsafe {
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // The parent's private pipe closing must also stop a hung PrintWindow
    // when the parent itself terminates abruptly, even without its Drop.
    let (requests, next) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("composer-lifetime".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            let mut byte = [0];
            while input.read_exact(&mut byte).is_ok() && byte == *b"F" {
                if requests.send(()).is_err() {
                    return;
                }
            }
            std::process::exit(0);
        })
        .ok()?;
    let mut surface: Option<Surface> = None;
    let mut output = io::stdout().lock();
    while next.recv().is_ok() {
        let size = bounds(pid, hwnd)?;
        if surface.as_ref().is_none_or(|s| s.size != size) {
            drop(surface.take());
            surface = Some(Surface::create(size)?);
        }
        let frame = surface.as_mut()?.measure(pid, hwnd)?;
        serde_json::to_writer(&mut output, &frame).ok()?;
        output.write_all(b"\n").ok()?;
        output.flush().ok()?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_unsafe_sampler_targets_before_allocating() {
        assert!(!dimensions(-1, i32::MAX));
        assert!(!dimensions(400, 0));
        assert!(!dimensions(8192, 8192));
        assert!(dimensions(3840, 2160));
        assert!(bounds(std::process::id(), HWND::default()).is_none());
        assert!(Sampler::start(0).is_none());
    }
}
