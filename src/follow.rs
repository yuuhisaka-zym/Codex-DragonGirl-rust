//! Follow Codex's desktop window in physical screen pixels. Only a normal-mode
//! snapshot queries a confirmed desktop host's CODEX_HOME. Window tracking and
//! offline tests need neither that path nor any account data.
mod profile;
use crate::geometry::Screen;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::{
    core::{Owned, BOOL, PWSTR},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::{MonitorFromPoint, MonitorFromRect, MONITOR_DEFAULTTONULL},
        },
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
    },
};

type Frame = [i32; 4];

#[derive(Debug, Clone, Copy)]
struct Host {
    id: isize,
    pid: u32,
    bounds: Frame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    pid: u32,
    id: isize,
    visible: bool,
}

#[derive(Default)]
struct Windows {
    // An iconic window is a valid target of "找到窗口", never a follow target.
    owners: Vec<Owner>,
    candidates: Vec<(u32, Option<Host>)>,
}

pub struct Follower {
    host: Option<Host>,
    offset: [f64; 2],
    foreground: isize,
    scan_after: Instant,
    clear_after: Instant,
    repair_after: Instant,
    desktop_order: Option<(isize, Instant)>,
    processes: HashMap<u32, bool>,
    owners: Vec<Owner>,
    homes: HashMap<u32, Option<(String, PathBuf)>>,
    pinned: Option<Vec<u32>>,
    snapshot_dirty: bool,
    snapshot: Value,
}

impl Default for Follower {
    fn default() -> Self {
        Self {
            host: None,
            offset: [1.0, 1.0],
            foreground: 0,
            scan_after: Instant::now(),
            clear_after: Instant::now(),
            repair_after: Instant::now(),
            desktop_order: None,
            processes: HashMap::new(),
            owners: vec![],
            homes: HashMap::new(),
            pinned: None,
            snapshot_dirty: true,
            snapshot: Value::Null,
        }
    }
}

impl Follower {
    pub fn place_sized(&self, [w, h]: [i32; 2], work: Frame) -> Option<[i32; 2]> {
        Some(place(self.host?.bounds, [0, 0, w, h], self.offset, work))
    }

    pub fn set_pinned(&mut self, instance: Option<&Value>) {
        let pids = instance.map(instance_pids);
        if self.pinned != pids {
            self.pinned = pids;
            self.scan_after = Instant::now();
        }
    }

    pub fn take_snapshot(&mut self) -> Option<Value> {
        if !std::mem::take(&mut self.snapshot_dirty) {
            return None;
        }
        let current = self.host.map_or(0, |h| h.pid);
        let front = pid(hwnd(self.foreground));
        let mut ids: Vec<_> = self.owners.iter().map(|w| w.pid).collect();
        ids.sort_unstable();
        ids.dedup();
        self.homes.retain(|owner, _| ids.contains(owner));
        let mut processes = Vec::new();
        for owner in ids {
            if let Some((_, home)) = self
                .homes
                .entry(owner)
                .or_insert_with(|| profile::resolve(owner))
            {
                processes.push(json!({"pid":owner,"home":home,"frontmost":owner==front}));
            }
        }
        let app = self
            .homes
            .get(&current)
            .and_then(Option::as_ref)
            .or_else(|| self.homes.values().flatten().min_by_key(|(file, _)| file))
            .map(|(file, _)| file);
        let value = json!({"pid":current,"frontmost":current!=0 && current==front,
            "appPath":app,"processes":processes});
        if self.snapshot == value {
            return None;
        }
        self.snapshot = value.clone();
        Some(value)
    }

    pub fn focus(&self, instance: &Value) -> bool {
        let ids = instance_pids(instance);
        let front = pid(unsafe { GetForegroundWindow() });
        let Some(owner) = focus_target(&self.owners, &ids, front, self.host.map(|h| h.pid)) else {
            return false;
        };
        let mut window = hwnd(owner.id);
        if pid(window) != owner.pid
            || !is_host_process(owner.pid)
            || !unsafe { IsWindowVisible(window) }.as_bool()
        {
            return false;
        }
        unsafe {
            // SW_RESTORE on a maximized window would unmaximize it.
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            if !IsWindowEnabled(window).as_bool() {
                let Ok(popup) = GetWindow(window, GW_ENABLEDPOPUP) else {
                    return false;
                };
                if pid(popup) != owner.pid
                    || !IsWindowVisible(popup).as_bool()
                    || !IsWindowEnabled(popup).as_bool()
                {
                    return false;
                }
                window = popup;
            }
            SetForegroundWindow(window).as_bool()
        }
    }

    pub fn focus_completed(&self, instance: &Value) -> bool {
        let Some(host) = self.host else {
            return false;
        };
        let window = hwnd(host.id);
        let foreground = unsafe { GetForegroundWindow() };
        // An unrelated app may have taken focus while the click was queued.
        instance_pids(instance).contains(&host.pid)
            && (foreground == window
                || foreground == hwnd(self.foreground)
                || pid(foreground) == std::process::id())
            && pid(window) == host.pid
            && visible_frame(window).is_some()
            && unsafe { IsWindowEnabled(window) }.as_bool()
            && is_host_process(host.pid)
            && (foreground == window || unsafe { SetForegroundWindow(window) }.as_bool())
    }

    pub fn target(&self) -> Option<(isize, Frame)> {
        self.host.map(|h| (h.id, h.bounds))
    }

    // The desktop pet is independent of the account binding. Prefer the
    // active Codex window there, but never draw over an unrelated application.
    pub fn wave_target(&self, follow: bool) -> Option<(isize, Frame)> {
        if !follow {
            let front = unsafe { GetForegroundWindow() };
            let id = front.0 as isize;
            if self
                .owners
                .iter()
                .any(|owner| owner.visible && owner.id == id && owner.pid == pid(front))
                && unsafe { IsWindowEnabled(front) }.as_bool()
            {
                return visible_frame(front).map(|frame| (id, frame));
            }
        }
        self.target()
    }

    pub fn offset(&self) -> [f64; 2] {
        self.offset
    }

    pub fn set_offset(&mut self, offset: [f64; 2]) {
        if offset.iter().all(|value| value.is_finite()) {
            self.offset = offset.map(|value| value.clamp(0.0, 1.0));
        }
    }

    pub fn set_offset_from_rect(&mut self, pet: Frame) {
        let Some(Host { bounds, .. }) = self.host else {
            return;
        };
        for axis in 0..2 {
            let room = travel(bounds, pet, axis);
            if room > 0 {
                let delta = pet[axis] - bounds[axis];
                self.offset[axis] = (f64::from(delta) / f64::from(room)).clamp(0.0, 1.0);
            }
        }
    }

    pub fn composer_target(&self) -> Option<(isize, &std::path::Path)> {
        let host = self.host?;
        let (_, home) = self.homes.get(&host.pid)?.as_ref()?;
        Some((host.id, home.as_path()))
    }

    pub fn foreground_changed(&self) -> bool {
        unsafe { GetForegroundWindow() }.0 as isize != self.foreground
    }

    /// Return the anchor's monitor. Size the pet only once, at the new DPI.
    pub fn update(&mut self, pet: isize) -> Option<Screen> {
        let foreground = unsafe { GetForegroundWindow() }.0 as isize;
        let now = Instant::now();
        let previous = self.host.map(|h| h.pid);
        if now >= self.scan_after || self.foreground != foreground {
            if now >= self.clear_after {
                self.processes.clear();
                self.homes.clear();
                self.snapshot_dirty = true;
                self.clear_after = now + Duration::from_secs(3);
            }
            let windows = discover(pet, &mut self.processes);
            self.snapshot_dirty |= self.foreground != foreground || self.owners != windows.owners;
            self.owners = windows.owners;
            self.foreground = foreground;
            self.host = select(
                &windows.candidates,
                pid(hwnd(foreground)),
                previous,
                self.pinned.as_deref(),
            );
            self.scan_after = now + Duration::from_millis(250);
        } else if let Some(host) = self.host {
            // Track motion on every tick. Enumeration and process lookup stay
            // off this path while dragging or resizing the host.
            let window = hwnd(host.id);
            self.host = visible_frame(window)
                .filter(|_| pid(window) == host.pid && unsafe { IsWindowEnabled(window) }.as_bool())
                .map(|bounds| Host { bounds, ..host });
            if self.host.is_none() {
                self.scan_after = now;
            }
        }
        self.snapshot_dirty |= self.host.map(|h| h.pid) != previous;
        let host = self.host?;
        let maximized = unsafe { IsZoomed(hwnd(host.id)) }.as_bool();
        host_screen(host.bounds, self.offset, maximized)
    }

    pub(crate) fn desktop_policy(&self, front: HWND) -> Option<bool> {
        if front.is_invalid() || visible_frame(front).is_none() {
            return None;
        }
        unsafe {
            if GetWindowLongPtrW(front, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 {
                return None;
            }
            let mut class = [0u16; 64];
            let count = GetClassNameW(front, &mut class) as usize;
            let host = self.owners.iter().any(|owner| {
                owner.visible && owner.id == front.0 as isize && owner.pid == pid(front)
            }) && IsWindowEnabled(front).as_bool();
            Some(desktop_above(&class[..count], host))
        }
    }

    pub fn clear_desktop_order(&mut self) {
        self.desktop_order = None;
    }

    /// Windows desktop mode uses a normal Z band. Never change the activation
    /// or position of another app. Layers are ordered from the pet to the
    /// bubble, with each input surface immediately above its own WebView.
    pub fn stack_desktop<const N: usize>(&mut self, layers: [Option<HWND>; N], force: bool) {
        let front = unsafe { GetForegroundWindow() };
        let key = front.0 as isize;
        if !force
            && self.desktop_order.is_some_and(|(prior, checked)| {
                prior == key && checked.elapsed() < Duration::from_millis(500)
            })
        {
            return;
        }
        self.desktop_order = Some((key, Instant::now()));
        // Include the hidden, warm bubble. Its previous topmost bit must not
        // bring a future notification back over an unrelated foreground app.
        for &window in layers.iter().flatten() {
            crate::native::topmost(window, false);
        }
        if layers.contains(&Some(front)) {
            return;
        }
        let Some(raise) = self.desktop_policy(front) else {
            return;
        };
        unsafe {
            let Some(order) = visible_windows() else {
                return;
            };
            if !needs_desktop_move(&order, &layers, front, raise) || GetForegroundWindow() != front
            {
                return;
            }
            let anchor = if raise { HWND_TOP } else { front };
            for window in layers.into_iter().flatten() {
                if IsWindowVisible(window).as_bool() {
                    let _ = SetWindowPos(
                        window,
                        Some(anchor),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
        }
    }

    /// Set only our pet's Z order, never activate any window. A foreground
    /// editor covering Codex must also cover the pet when switching apps.
    pub fn stack(&mut self, pet: isize) {
        let Some(host) = self.host else { return };
        let (pet, host_window) = (hwnd(pet), hwnd(host.id));
        if pid(pet) != std::process::id() || pid(host_window) != host.pid {
            return;
        }
        unsafe {
            if !IsWindowVisible(pet).as_bool() || IsIconic(host_window).as_bool() {
                return;
            }
            let topmost = |w| GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            let mut above = GetWindow(host_window, GW_HWNDPREV).ok();
            // Skip hidden helpers, bounding traversal if the Z order changes.
            for _ in 0..128 {
                let Some(w) = above else { break };
                if w == pet || (IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool()) {
                    break;
                }
                above = GetWindow(w, GW_HWNDPREV).ok();
            }
            let floating = topmost(host_window);
            if above == Some(pet) && topmost(pet) == floating {
                return;
            }
            let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE;
            let move_after = |anchor| SetWindowPos(pet, Some(anchor), 0, 0, 0, 0, flags);
            if topmost(pet) != floating
                && move_after(if floating {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                })
                .is_err()
            {
                return;
            }
            let anchor = above
                .filter(|&w| w != pet && topmost(w) == floating)
                .unwrap_or(HWND_TOP);
            let _ = move_after(anchor);
            // Windows can accept HWND_TOP for a newly launched background
            // process while leaving it below the active host. Verify the real
            // order before retrying. Never lift over an unrelated foreground.
            if !floating
                && Instant::now() >= self.repair_after
                && GetForegroundWindow() == host_window
                && visible_windows().is_some_and(|order| {
                    needs_desktop_move(&order, &[Some(pet)], host_window, true)
                })
                && GetForegroundWindow() == host_window
            {
                self.repair_after = Instant::now() + Duration::from_secs(1);
                // Move only this pet to the front of the ordinary window band.
                // No activation or persistent topmost setting. The next tick
                // also reconciles the topmost bit if the second call fails.
                if move_after(HWND_TOPMOST).is_ok() {
                    let _ = move_after(HWND_NOTOPMOST);
                }
            }
        }
    }
}

fn travel(host: Frame, pet: Frame, axis: usize) -> i32 {
    let span = |r: Frame| r[axis + 2] - r[axis];
    (span(host) - span(pet)).max(0)
}

fn place(host: Frame, pet: Frame, offset: [f64; 2], work: Frame) -> [i32; 2] {
    std::array::from_fn(|axis| {
        let position =
            host[axis] + (f64::from(travel(host, pet, axis)) * offset[axis]).round() as i32;
        let end = work[axis + 2] - (pet[axis + 2] - pet[axis]);
        position.clamp(work[axis], end.max(work[axis]))
    })
}

// Select the monitor under the relative anchor, falling back to largest
// intersection if the anchor lies between monitors. Do not pin offscreen hosts.
fn host_screen(
    [left, top, right, bottom]: Frame,
    [x, y]: [f64; 2],
    maximized: bool,
) -> Option<Screen> {
    // A maximized GetWindowRect can extend several invisible border pixels
    // into the neighbouring display. Its anchor must stay on the host monitor.
    if !maximized {
        let anchor = POINT {
            x: left + (f64::from(right - left - 1) * x).round() as i32,
            y: top + (f64::from(bottom - top - 1) * y).round() as i32,
        };
        let screen = unsafe { MonitorFromPoint(anchor, MONITOR_DEFAULTTONULL) };
        if !screen.is_invalid() {
            return Screen::from_monitor(screen);
        }
    }
    let frame = RECT {
        left,
        top,
        right,
        bottom,
    };
    Screen::from_monitor(unsafe { MonitorFromRect(&frame, MONITOR_DEFAULTTONULL) })
}

// EnumWindows runs from front to back. Invisible layers are absent from
// the snapshot. Avoid moving a group that is already on the correct side.
fn needs_desktop_move(order: &[HWND], layers: &[Option<HWND>], front: HWND, raise: bool) -> bool {
    let Some(boundary) = order.iter().position(|&h| h == front) else {
        return false;
    };
    let mut previous = if raise { boundary } else { order.len() };
    for layer in layers.iter().flatten() {
        if let Some(index) = order.iter().position(|w| w == layer) {
            if index >= previous || (!raise && index < boundary) {
                return true;
            }
            previous = index;
        }
    }
    false
}

fn desktop_above(class: &[u16], enabled_host: bool) -> bool {
    enabled_host
        || class.iter().copied().eq("Progman".encode_utf16())
        || class.iter().copied().eq("WorkerW".encode_utf16())
}

fn hwnd(id: isize) -> HWND {
    HWND(id as _)
}

fn pid(window: HWND) -> u32 {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
    owner
}

fn is_host_name(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or_default();
    name.eq_ignore_ascii_case("Codex.exe") || name.eq_ignore_ascii_case("ChatGPT.exe")
}

pub(crate) fn is_host_process(pid: u32) -> bool {
    let Ok(raw) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let process = unsafe { Owned::new(raw) };
    process_path(*process).is_some_and(|path| is_host_name(&path))
}

fn process_path(process: HANDLE) -> Option<String> {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )
        .ok()?;
        String::from_utf16(&path[..length as usize]).ok()
    }
}

fn visible_frame(window: HWND) -> Option<Frame> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(window, &mut r).ok()?;
        (r.right > r.left && r.bottom > r.top).then_some([r.left, r.top, r.right, r.bottom])
    }
}

pub(crate) fn visible_windows() -> Option<Vec<HWND>> {
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        // EnumWindows is synchronous and runs the callback on this thread.
        if unsafe { IsWindowVisible(window) }.as_bool() {
            unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(window);
        }
        BOOL(1)
    }
    let mut windows: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(collect), LPARAM((&raw mut windows) as isize)) }.ok()?;
    Some(windows)
}

fn discover(pet: isize, processes: &mut HashMap<u32, bool>) -> Windows {
    let mut found = Windows::default();
    let Some(windows) = visible_windows() else {
        return found;
    };
    for window in windows {
        let owner = pid(window);
        if owner == 0
            || owner == std::process::id()
            || window == hwnd(pet)
            || !*processes
                .entry(owner)
                .or_insert_with(|| is_host_process(owner))
        {
            continue;
        }
        let minimized = unsafe { IsIconic(window) }.as_bool();
        let bounds = visible_frame(window);
        let mut class = [0u16; 64];
        let count = unsafe {
            if GetWindow(window, GW_OWNER).is_ok_and(|parent| IsWindowVisible(parent).as_bool()) {
                continue;
            }
            GetClassNameW(window, &mut class)
        };
        let name = String::from_utf16_lossy(&class[..count as usize]);
        let seen = found.candidates.iter().any(|&(id, _)| id == owner);
        if name == "#32770" {
            if !seen && bounds.is_some() {
                found.candidates.push((owner, None));
            }
            continue;
        }
        if name == "#32768"
            || (!minimized && !bounds.is_some_and(|b| b[2] - b[0] >= 400 && b[3] - b[1] >= 300))
            || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 != 0
        {
            continue;
        }
        found.owners.push(Owner {
            pid: owner,
            id: window.0 as isize,
            visible: bounds.is_some(),
        });
        let Some(bounds) = bounds.filter(|_| !seen) else {
            continue;
        };
        let host = Host {
            id: window.0 as isize,
            pid: owner,
            bounds,
        };
        found.candidates.push((
            owner,
            unsafe { IsWindowEnabled(window) }.as_bool().then_some(host),
        ));
    }
    found
}

fn instance_pids(instance: &Value) -> Vec<u32> {
    instance["pids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| u32::try_from(v.as_u64()?).ok().filter(|&p| p != 0))
        .collect()
}

fn focus_target(
    owners: &[Owner],
    pids: &[u32],
    front: u32,
    previous: Option<u32>,
) -> Option<Owner> {
    owners
        .iter()
        .copied()
        .filter(|w| pids.contains(&w.pid))
        .min_by_key(|w| (w.pid != front, Some(w.pid) != previous, !w.visible))
}

// Keep a background host when the user switches to an unrelated application.
// A modal dialog on the selected host suppresses the pet instead of retargeting.
fn select(
    candidates: &[(u32, Option<Host>)],
    foreground: u32,
    previous: Option<u32>,
    pinned: Option<&[u32]>,
) -> Option<Host> {
    candidates
        .iter()
        .filter(|c| pinned.is_none_or(|allowed| allowed.contains(&c.0)))
        .min_by_key(|c| (c.0 != foreground, Some(c.0) != previous, c.1.is_none()))
        .and_then(|c| c.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: Host = Host {
        id: 25,
        pid: 3,
        bounds: [-1300, 0, 300, 900],
    };
    const LEFT: Frame = [-1600, 0, 0, 960];
    const PET: Frame = [0, 0, 200, 300];

    #[test]
    fn ordinary_desktop_mode_yields_to_other_apps_and_modal_windows() {
        let raise =
            |class: &str, host| desktop_above(&class.encode_utf16().collect::<Vec<_>>(), host);
        assert!(raise("Progman", false));
        assert!(raise("WorkerW", false));
        assert!(raise("Chrome_WidgetWin_1", true));
        assert!(!raise("Chrome_WidgetWin_1", false));
        assert!(!raise("#32770", false));
        assert!(!raise("WorkerWChild", false));
    }

    #[test]
    fn follow_repair_only_when_the_host_actually_covers_the_pet() {
        let [host, pet, other, input] = [21, 22, 23, 24].map(hwnd);
        let covered = |order: &[HWND]| needs_desktop_move(order, &[Some(pet)], host, true);
        assert!(covered(&[host, other, input, pet]));
        assert!(!covered(&[other, input, pet, host]));
        assert!(!covered(&[host, other]));
        assert!(!covered(&[pet, other]));
    }

    #[test]
    fn desktop_stacks_every_visible_layer_and_ignores_hidden_ones() {
        let [front, pet, hit, bubble, ellipse, other] = [1, 2, 3, 4, 5, 6].map(hwnd);
        let layers = [pet, hit, bubble, ellipse].map(Some);
        let needs = |order: &[HWND], raise| needs_desktop_move(order, &layers, front, raise);

        let behind = [front, other, ellipse, bubble, hit, pet];
        let above = [ellipse, bubble, hit, other, pet, front];
        assert!(!needs(&behind, false));
        assert!(needs(&behind, true));
        assert!(needs(&above, false));
        assert!(!needs(&above, true));
        // A new bubble or an invisible hit surface can be higher than the
        // active application even though the portrait itself is below it.
        assert!(needs(&[ellipse, bubble, front, hit, pet], false));
        assert!(needs(&[hit, front, pet], false));
        assert!(needs(&[front, hit, pet, ellipse, bubble], false));
        assert!(!needs(&[front, hit, pet], false));
        assert!(!needs(&[hit, pet, front], true));
        assert!(!needs(&[front, other], false));
        assert!(!needs(&[hit, pet], false));
    }

    #[test]
    fn recognizes_only_host_executables() {
        assert!(is_host_name(r"C:\Program Files\Codex\Codex.EXE"));
        assert!(is_host_name("ChatGPT.exe"));
        for other in [
            "dragon-girl-rust.exe",
            "Codex-DragonGirl.exe",
            "electron.exe",
            "mycodex.exe",
        ] {
            assert!(!is_host_name(other));
        }
    }

    #[test]
    fn switch_to_unrelated_app_preserves_host_but_modal_suppresses_it() {
        let other = Host {
            pid: 4,
            id: 26,
            ..HOST
        };
        let hosts = [(4, Some(other)), (3, Some(HOST))];
        assert_eq!(select(&hosts, 99, Some(3), None).unwrap().id, 25);
        assert_eq!(select(&hosts, 4, Some(3), None).unwrap().id, 26);
        assert_eq!(select(&hosts, 4, Some(3), Some(&[3])).unwrap().id, 25);
        assert!(select(&hosts, 4, Some(3), Some(&[])).is_none());
        assert!(select(&[(4, Some(other)), (3, None)], 3, None, None).is_none());
        assert!(select(&[], 3, Some(3), None).is_none());
    }

    #[test]
    fn find_window_uses_selected_account_even_when_minimized() {
        let iconic = Owner {
            pid: 3,
            id: 30,
            visible: false,
        };
        let active = Owner {
            pid: 4,
            id: 40,
            visible: true,
        };
        let other = Owner {
            pid: 3,
            id: 31,
            visible: true,
        };
        let owners = [active, iconic];
        let wanted = instance_pids(&json!({"pids":[3,0,-1,4_294_967_296_u64,"4"]}));
        assert_eq!(wanted, [3]);
        assert_eq!(focus_target(&owners, &wanted, 4, Some(4)), Some(iconic));
        assert_eq!(
            focus_target(&[iconic, other], &wanted, 4, None),
            Some(other)
        );
        assert_eq!(focus_target(&owners, &[3, 4], 99, Some(3)), Some(iconic));
        assert_eq!(focus_target(&owners, &[3, 4], 4, Some(3)), Some(active));
        assert_eq!(focus_target(&owners, &[9], 4, Some(4)), None);
        assert_eq!(focus_target(&owners, &[], 4, None), None);
        let follower = Follower {
            host: Some(HOST),
            ..Default::default()
        };
        assert!(!follower.focus_completed(&json!({"pids":[4]})));
    }

    #[test]
    fn background_and_iconic_profiles_remain_in_snapshot_without_visible_host() {
        let owners = vec![
            Owner {
                pid: 4,
                id: 40,
                visible: false,
            },
            Owner {
                pid: 3,
                id: 30,
                visible: false,
            },
            Owner {
                pid: 3,
                id: 31,
                visible: false,
            },
        ];
        let homes = HashMap::from([
            (
                3,
                Some(("Codex.exe".to_owned(), PathBuf::from(r"C:\first"))),
            ),
            (
                4,
                Some(("Codex.exe".to_owned(), PathBuf::from(r"C:\second"))),
            ),
        ]);
        let mut f = Follower {
            owners,
            homes,
            ..Default::default()
        };
        let initial = f.take_snapshot().unwrap();
        assert_eq!(initial["pid"], 0);
        assert_eq!(initial["processes"].as_array().unwrap().len(), 2);
        assert_eq!(initial["processes"][0]["pid"], 3);
        assert_eq!(initial["processes"][1]["home"], r"C:\second");
        f.snapshot_dirty = true;
        assert!(f.take_snapshot().is_none());
        f.owners.retain(|owner| owner.pid != 3);
        f.snapshot_dirty = true;
        let updated = f.take_snapshot().unwrap();
        assert_eq!(updated["processes"].as_array().unwrap().len(), 1);
        assert_eq!(updated["processes"][0]["pid"], 4);
    }

    #[test]
    fn cross_dpi_uses_physical_size_and_clamps_to_work_area() {
        let right = [0, 0, 2560, 1440];
        let larger = [0, 0, 300, 450];
        assert_eq!(place(HOST.bounds, PET, [0.0, 0.0], LEFT), [-1300, 0]);
        assert_eq!(place(HOST.bounds, PET, [1.0, 1.0], right), [100, 600]);
        assert_eq!(place(HOST.bounds, larger, [1.0, 1.0], right), [0, 450]);
        assert_eq!(
            place([-1608, -8, 8, 968], PET, [1.0, 1.0], LEFT),
            [-200, 660]
        );
    }

    #[test]
    fn drag_offset_scales_on_resize_and_stays_valid_for_small_hosts() {
        let mut follower = Follower {
            host: Some(HOST),
            ..Follower::default()
        };
        follower.set_offset_from_rect([-600, 150, -400, 450]);
        assert_eq!(follower.offset(), [0.5, 0.25]);
        assert_eq!(
            place([-1400, 40, -200, 740], PET, follower.offset(), LEFT),
            [-900, 140]
        );
        follower.set_offset_from_rect([0, 0, 1800, 960]);
        assert_eq!(follower.offset(), [0.5, 0.25]);
        follower.set_offset([-1.0, 2.0]);
        follower.set_offset([f64::NAN, 0.1]);
        assert_eq!(follower.offset(), [0.0, 1.0]);
    }
}
