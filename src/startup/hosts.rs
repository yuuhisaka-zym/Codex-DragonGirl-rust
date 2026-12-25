//! A desktop window establishes a host. Its process lifetime, not the
//! visibility or lifetime of that window, determines when it goes away.
use std::collections::BTreeMap;
use windows::{
    core::{Owned, Result as WinResult, BOOL, PWSTR},
    Win32::{
        Foundation::{ERROR_NO_MORE_FILES, FILETIME, HWND, LPARAM, RECT, STILL_ACTIVE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{
                GetExitCodeProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
            WS_EX_TOOLWINDOW,
        },
    },
};

#[derive(Default)]
pub(super) struct Hosts {
    known: BTreeMap<u32, u64>,
}

impl Hosts {
    pub(super) fn include(&mut self, ids: &[String]) {
        // A host first seen during manual quit may already be in the tray
        // when the supervisor wakes up. Creation times are rechecked on scan.
        for (pid, birth) in Self::seeded(ids).known {
            self.known.entry(pid).or_insert(birth);
        }
    }

    pub(super) fn seeded(ids: &[String]) -> Self {
        // Seeds never add a PID to the process snapshot. Even a windowless
        // match has to pass the live name, session and creation time checks.
        let known = ids
            .iter()
            .filter_map(|id| {
                let (pid, birth) = id.split_once(':')?;
                let (pid, birth) = (pid.parse::<u32>().ok()?, birth.parse::<u64>().ok()?);
                (pid != 0 && birth != 0 && *id == format!("{pid}:{birth}")).then_some((pid, birth))
            })
            .collect();
        Self { known }
    }

    pub(super) fn scan(&mut self) -> Result<Vec<String>, String> {
        let scan = session_id(std::process::id()).and_then(|session| {
            self.refresh(candidates()?, |pid, window| inspect(pid, window, session))
        });
        scan.map_err(|err| format!("暂时无法确认 Codex 或 ChatGPT 进程状态：{err}"))
    }

    fn refresh(
        &mut self,
        candidates: Candidates,
        mut inspect: impl FnMut(u32, Option<HWND>) -> WinResult<Option<u64>>,
    ) -> WinResult<Vec<String>> {
        let mut next = BTreeMap::new();
        for (pid, window) in candidates {
            if window.is_none() && !self.known.contains_key(&pid) {
                continue; // CLI and Electron helpers without a main window.
            }
            let Some(birth) = inspect(pid, window)? else {
                continue;
            };
            if window.is_some() || self.known.get(&pid) == Some(&birth) {
                next.insert(pid, birth);
            }
        }
        // Commit only a complete scan. A transient Win32 error must not
        // forget a tray host or lift the user's pause.
        self.known = next;
        let mut ids: Vec<_> = self
            .known
            .iter()
            .map(|(pid, birth)| format!("{pid}:{birth}"))
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }
}

fn host_name(path: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or_default();
    file.eq_ignore_ascii_case("Codex.exe") || file.eq_ignore_ascii_case("ChatGPT.exe")
}

fn pid_of(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn main_window(window: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(window).as_bool()
            || GetWindow(window, GW_OWNER).is_ok()
            || GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
        {
            return false;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(window, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if matches!(
            class.as_str(),
            "" | "#32768" | "#32770" | "ConsoleWindowClass"
        ) {
            return false;
        }
        let mut rect = RECT::default();
        IsIconic(window).as_bool()
            || (GetWindowRect(window, &mut rect).is_ok()
                && rect.right.saturating_sub(rect.left) >= 400
                && rect.bottom.saturating_sub(rect.top) >= 300)
    }
}

type Candidates = BTreeMap<u32, Option<HWND>>;

fn candidates() -> WinResult<Candidates> {
    // Filter by filename before opening handles. Access to unrelated windows
    // (e.g. elevated processes) is not needed to identify the host.
    let snapshot = unsafe { Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?) };
    let mut row = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Candidates::new();
    unsafe { Process32FirstW(*snapshot, &mut row)? };
    loop {
        let len = row
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(row.szExeFile.len());
        if host_name(&String::from_utf16_lossy(&row.szExeFile[..len])) {
            found.insert(row.th32ProcessID, None);
        }
        if let Err(err) = unsafe { Process32NextW(*snapshot, &mut row) } {
            if err.code() == ERROR_NO_MORE_FILES.to_hresult() {
                break;
            }
            return Err(err);
        }
    }
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        // EnumWindows calls synchronously on this thread.
        let found = unsafe { &mut *(data.0 as *mut Candidates) };
        if let Some(slot) = found.get_mut(&pid_of(window)) {
            if slot.is_none() && main_window(window) {
                *slot = Some(window);
            }
        }
        BOOL(1)
    }
    if !found.is_empty() {
        unsafe { EnumWindows(Some(collect), LPARAM((&raw mut found) as isize))? };
    }
    Ok(found)
}

fn session_id(pid: u32) -> WinResult<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session)? };
    Ok(session)
}

fn inspect(pid: u32, window: Option<HWND>, session: u32) -> WinResult<Option<u64>> {
    if session_id(pid)? != session {
        return Ok(None);
    }
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        let mut path = vec![0u16; 32768];
        let mut size = path.len() as u32;
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut size,
        )?;
        if !host_name(&String::from_utf16_lossy(&path[..size as usize])) {
            return Ok(None);
        }
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        GetProcessTimes(*process, created, exited, kernel, user)?;
        let mut status = 0;
        GetExitCodeProcess(*process, &mut status)?;
        if status != STILL_ACTIVE.0 as u32 {
            return Ok(None);
        }
        if window.is_some_and(|hwnd| pid_of(hwnd) != pid) {
            // The window disappeared or changed owner during enumeration.
            // Retry without attaching a stale HWND to a reused PID.
            return Err(windows::Win32::Foundation::ERROR_INVALID_WINDOW_HANDLE.into());
        }
        // Match DragonStartup.cs DateTime.Utc ticks. FILETIME starts in 1601.
        let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
        Ok(Some(ticks + 504_911_232_000_000_000))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_desktop_image_names_are_candidates() {
        assert!(host_name(r"C:\App\CODEX.exe"));
        assert!(host_name("chatGPT.EXE"));
        assert!(!host_name(r"C:\Codex.exe\helper.exe"));
        assert!(!host_name("codex-cli.exe"));
    }

    #[test]
    fn pause_preserves_a_new_tray_host_seen_only_during_quit() {
        let mut hosts = Hosts::seeded(&["1:100".into()]);
        hosts.include(&["1:100".into(), "2:200".into()]);
        let ids = hosts
            .refresh([(2, None)].into(), |_, _| Ok(Some(200)))
            .unwrap();
        assert_eq!(ids, ["2:200"]);
    }

    #[test]
    fn discovers_only_main_windows_and_tracks_them_until_exit() {
        let mut hosts = Hosts::default();
        let window = Some(HWND::default());
        let pids = [
            (2, window),
            (11, window),
            (3, None),
            (2, window),
            (4, window),
        ];
        let ids = hosts
            .refresh(pids.into(), |pid, _| {
                assert_ne!(pid, 3); // windowless CLI
                Ok((pid != 4).then_some(123)) // wrong session or image
            })
            .unwrap();
        assert_eq!(ids, ["11:123", "2:123"]);
        let hidden = [(2, None), (11, None)];
        assert_eq!(
            hosts.refresh(hidden.into(), |_, _| Ok(Some(123))).unwrap(),
            ids
        );
        assert!(hosts
            .refresh(BTreeMap::new(), |_, _| unreachable!())
            .unwrap()
            .is_empty());
        assert!(hosts
            .refresh(hidden.into(), |_, _| unreachable!())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn restored_tray_hosts_require_exact_birth_even_after_a_failed_scan() {
        let mut hosts = Hosts::seeded(&["1:100".into(), "2:200".into(), "3:bad".into()]);
        let hidden = [(1, None), (2, None), (3, None)];
        let failed = hosts.refresh(hidden.into(), |pid, _| match pid {
            1 => Ok(None),
            _ => Err(windows::Win32::Foundation::ERROR_ACCESS_DENIED.into()),
        });
        assert!(failed.is_err());
        let ids = hosts
            .refresh(hidden.into(), |pid, _| {
                assert_ne!(pid, 3);
                Ok(Some(100)) // PID 2 was recycled for a CLI.
            })
            .unwrap();
        assert_eq!(ids, ["1:100"]);
        let ids = hosts
            .refresh([(2, Some(HWND::default()))].into(), |_, _| Ok(Some(300)))
            .unwrap();
        assert_eq!(ids, ["2:300"]);
    }
}
