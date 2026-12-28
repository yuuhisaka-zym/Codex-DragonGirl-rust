//! Read-only conversation usage and native composer anchoring.
//! Only the sampler process touches pixels. The main UI thread never waits for
//! PrintWindow, database access or a worker to exit.
mod anchor;
mod sampler;

use crate::composer_usage::Reader;
pub(crate) use sampler::run_sampler;
use sampler::{Frame, Sampler};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};

const POLL: Duration = Duration::from_millis(500);
const GRACE: Duration = Duration::from_millis(2200);
const STABLE: Duration = Duration::from_secs(10);
const RETRY_SECONDS: [u64; 5] = [2, 4, 8, 16, 32];

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub right: i32,
    pub center_y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub dark: bool,
}

// Keep integer rounding at each boundary to roll 999.95K into 1M.
fn compact(value: i64) -> String {
    let mut divisor = 1_i64;
    for unit in ["", "K", "M", "B", "T", "P"] {
        let tenths = (value * 10 + divisor / 2) / divisor;
        if tenths < 10_000 {
            let number = tenths / 10;
            let tenth = tenths % 10;
            return if tenth == 0 {
                format!("{number}{unit}")
            } else {
                format!("{number}.{tenth}{unit}")
            };
        }
        divisor *= 1000;
    }
    "—".to_string()
}

fn usage_text(latest: Option<i64>, cache_hit: Option<f64>) -> String {
    let count = latest
        .filter(|x| (0..=9_007_199_254_740_991).contains(x))
        .map(compact)
        .unwrap_or_else(|| "—".into());
    let hit = cache_hit
        .filter(|x| (0.0..=1.0).contains(x))
        .map(|x| format!("{:.1}%", x * 100.))
        .unwrap_or_else(|| "—".into());
    format!("本轮 {count} · 缓存 {hit}")
}

#[derive(Default)]
struct Retry {
    failures: usize,
    after: Option<Instant>,
    stable_since: Option<Instant>,
}

impl Retry {
    fn failed(&mut self, now: Instant) {
        self.stable_since = None;
        self.after = RETRY_SECONDS
            .get(self.failures)
            .map(|seconds| now + Duration::from_secs(*seconds));
        self.failures += 1;
    }

    fn success(&mut self, now: Instant) {
        if now.duration_since(*self.stable_since.get_or_insert(now)) >= STABLE {
            self.failures = 0;
            self.after = None;
        }
    }

    fn paused(&self) -> bool {
        self.failures > RETRY_SECONDS.len()
    }
}

struct State {
    status: &'static str,
    message: Option<(String, Frame, Instant)>,
}

impl State {
    fn hidden(status: &'static str) -> Self {
        Self {
            status,
            message: None,
        }
    }

    fn label(&self, hwnd: isize) -> Result<Label, &'static str> {
        let (text, frame, confirmed) = self.message.as_ref().ok_or(self.status)?;
        if confirmed.elapsed() > GRACE {
            return Err("waiting-anchor");
        }
        let bounds = crate::native::rect(HWND(hwnd as _)).ok_or("waiting-anchor")?;
        placement(text, frame, bounds)
    }
}

// Use the actual window rectangle in physical pixels, including on mixed-DPI
// desktops. Ignore pre-resize frames until the new toolbar has been located.
fn placement(text: &str, frame: &Frame, bounds: [i32; 4]) -> Result<Label, &'static str> {
    let [x, y, right, bottom] = bounds;
    let Some(anchor) = frame.anchor else {
        return Err("waiting-anchor");
    };
    let scale = anchor.scale;
    if right - x != frame.width
        || bottom - y != frame.height
        || !(0.45..=3.5).contains(&scale)
        || anchor.left < 0
        || anchor.right > frame.width
        || !(0..frame.height).contains(&anchor.y)
    {
        return Err("waiting-anchor");
    }
    let width = ((anchor.right - anchor.left) as f64 - 6. * scale)
        .min(440. * scale)
        .floor();
    if width < 65. * scale {
        return Err("waiting-space");
    }
    Ok(Label {
        text: text.to_owned(),
        right: x + anchor.right - (6. * scale).round() as i32,
        center_y: y + anchor.y - (2. * scale).round() as i32,
        width: width as i32,
        height: (24. * scale).ceil() as i32 + 4,
        scale,
        dark: anchor.dark,
    })
}

struct Session {
    id: isize,
    home: PathBuf,
    state: Arc<Mutex<State>>,
    // Dropping this endpoint interrupts polling, including an outstanding frame.
    _lifetime: mpsc::Sender<()>,
}

#[derive(Default)]
pub struct Monitor {
    session: Option<Session>,
    status: Option<&'static str>,
}

impl Monitor {
    pub fn status(&self) -> &'static str {
        self.status.unwrap_or("disabled")
    }

    pub fn update(&mut self, host: Option<(isize, &Path)>) -> Option<Label> {
        let Some((id, home)) = host.filter(|(id, p)| *id != 0 && p.is_absolute()) else {
            self.session = None;
            self.status = None;
            return None;
        };
        if self
            .session
            .as_ref()
            .is_none_or(|s| s.id != id || s.home != home)
        {
            self.session = None;
            let state = Arc::new(Mutex::new(State::hidden("waiting-data")));
            let (tx, rx) = mpsc::channel();
            let path = home.to_path_buf();
            let sink = state.clone();
            if std::thread::Builder::new()
                .name("composer-monitor".into())
                .spawn(move || observe(id, &path, &rx, &sink))
                .is_err()
            {
                self.status = Some("unavailable");
                return None;
            }
            self.session = Some(Session {
                id,
                home: home.to_path_buf(),
                state,
                _lifetime: tx,
            });
        }
        let session = self.session.as_ref()?;
        let result = session.state.lock().ok()?.label(id);
        self.status = Some(result.as_ref().err().copied().unwrap_or("ready"));
        result.ok()
    }
}

fn observe(id: isize, home: &Path, stop: &mpsc::Receiver<()>, state: &Mutex<State>) {
    let mut reader = Reader::default();
    let mut thread = None;
    let mut sampler = None;
    let mut retry = Retry::default();
    let set = |next| {
        if let Ok(mut slot) = state.lock() {
            *slot = next;
        }
    };
    let foreground = || unsafe { GetForegroundWindow().0 as isize == id };
    let active = || matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) && foreground();
    let mut first = true;
    while first
        || matches!(
            stop.recv_timeout(POLL),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    {
        first = false;
        let usage = if active() {
            reader.refresh_while(home, active)
        } else {
            None
        };
        if !active() {
            sampler = None;
            retry.stable_since = None;
            set(State::hidden(if retry.paused() {
                "paused"
            } else {
                "waiting-host"
            }));
            continue;
        }
        let route = usage.as_ref().map(|u| &u.thread);
        if route != thread.as_ref() {
            // A new local conversation gets a fresh retry budget. Leaving a
            // conversation also drops the child's last position and pixels.
            thread = route.cloned();
            sampler = None;
            retry = Retry::default();
            set(State::hidden("waiting-data"));
        }
        if let Some(usage) = usage {
            if retry.paused() {
                set(State::hidden("paused"));
            } else if retry.after.is_none_or(|when| Instant::now() >= when) {
                let result = (|| {
                    if sampler.is_none() {
                        set(State::hidden("waiting-anchor"));
                        sampler = Some(Sampler::start(id)?);
                    }
                    sampler.as_mut()?.frame(active)
                })();
                let now = Instant::now();
                if !active() {
                    sampler = None;
                    retry.stable_since = None;
                    set(State::hidden("waiting-host"));
                } else if let Some(frame) = result {
                    retry.success(now);
                    let text = usage_text(usage.latest, usage.cache_hit);
                    set(State {
                        status: "waiting-anchor",
                        message: frame.anchor.map(|_| (text, frame, now)),
                    });
                } else {
                    sampler = None;
                    retry.failed(now);
                    set(State::hidden(if retry.paused() {
                        "paused"
                    } else {
                        "waiting-anchor"
                    }));
                }
            } else {
                set(State::hidden("waiting-anchor"));
            }
        } else {
            set(State::hidden("waiting-data"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composer::anchor::Anchor;

    #[test]
    fn display_only_latest_and_conversation_hit_rate() {
        assert_eq!(usage_text(None, None), "本轮 — · 缓存 —");
        assert_eq!(usage_text(Some(0), Some(0.)), "本轮 0 · 缓存 0.0%");
        assert_eq!(
            usage_text(Some(15_650), Some(0.815)),
            "本轮 15.7K · 缓存 81.5%"
        );
        assert_eq!(usage_text(Some(999_950), Some(1.)), "本轮 1M · 缓存 100.0%");
        assert_eq!(usage_text(Some(-1), Some(f64::NAN)), "本轮 — · 缓存 —");
        assert_eq!(compact(1_110_000_000_000_000), "1.1P");
    }

    #[test]
    fn bounded_capture_retries_and_recovery() {
        let mut retry = Retry::default();
        let now = Instant::now();
        for seconds in [2, 4, 8, 16, 32] {
            retry.failed(now);
            assert_eq!(retry.after, Some(now + Duration::from_secs(seconds)));
            assert!(!retry.paused());
            retry.success(now);
        }
        retry.failed(now);
        assert!(retry.paused());
        let mut next = Retry::default();
        next.failed(now);
        next.success(now);
        next.success(now + STABLE);
        next.failed(now + STABLE);
        assert_eq!(next.after, Some(now + STABLE + Duration::from_secs(2)));
    }

    #[test]
    fn physical_placement_hides_stale_geometry_or_too_narrow_gap() {
        let mut frame = Frame {
            width: 1700,
            height: 1200,
            anchor: Some(Anchor {
                left: 500,
                right: 1000,
                y: 1090,
                scale: 1.5,
                dark: true,
            }),
        };
        let bounds = [-1900, 20, -200, 1220];
        let label = placement("text", &frame, bounds).unwrap();
        assert_eq!(
            (label.right, label.center_y, label.width, label.height),
            (-909, 1107, 491, 40)
        );
        assert_eq!(
            placement("test", &frame, [0, 0, 1300, 1200]),
            Err("waiting-anchor")
        );
        frame.anchor.as_mut().unwrap().left = 910;
        assert_eq!(placement("test", &frame, bounds), Err("waiting-space"));
        let mut monitor = Monitor::default();
        assert_eq!(monitor.update(Some((1, Path::new("relative")))), None);
        assert_eq!(monitor.status(), "disabled");
    }
}
