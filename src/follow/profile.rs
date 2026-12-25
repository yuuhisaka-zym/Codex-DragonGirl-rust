//! The Windows x64 desktop app inherits CODEX_HOME at launch. Match the
//! upstream DragonBridge lookup for a verified GUI process only. Do not send
//! the environment block, proxy settings or application paths to a WebView.
use std::{
    mem::{offset_of, size_of},
    path::PathBuf,
};
use windows::{
    core::{Owned, BOOL},
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation},
    Win32::{
        Foundation::HANDLE,
        System::{
            Diagnostics::Debug::ReadProcessMemory,
            Memory::{
                VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS,
            },
            Threading::{
                IsWow64Process, OpenProcess, PEB, PROCESS_BASIC_INFORMATION,
                PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, RTL_USER_PROCESS_PARAMETERS,
            },
        },
    },
};

/// An inaccessible or malformed block must never imply the default account.
pub(super) fn resolve(owner: u32) -> Option<(String, PathBuf)> {
    if !cfg!(target_arch = "x86_64") || owner == 0 || owner == std::process::id() {
        return None;
    }
    // Verify the image on this very handle, even if a cached PID was reused.
    let process = unsafe {
        Owned::new(OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, owner).ok()?)
    };
    let path = super::process_path(*process)?;
    let mut wow64 = BOOL::default();
    unsafe {
        IsWow64Process(*process, &mut wow64).ok()?;
    }
    if wow64.as_bool() || !super::is_host_name(&path) {
        return None;
    }
    let mut info = PROCESS_BASIC_INFORMATION::default();
    let mut written = 0;
    unsafe {
        NtQueryInformationProcess(
            *process,
            ProcessBasicInformation,
            (&raw mut info).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            &mut written,
        )
        .ok()
        .ok()?;
    }
    if written as usize != size_of::<PROCESS_BASIC_INFORMATION>()
        || info.PebBaseAddress.is_null()
        || info.UniqueProcessId != owner as usize
    {
        return None;
    }
    // On x64 the environment pointer immediately follows the public prefix
    // of RTL_USER_PROCESS_PARAMETERS (after the CommandLine descriptor).
    let mut address = info.PebBaseAddress as usize;
    for offset in [
        offset_of!(PEB, ProcessParameters),
        size_of::<RTL_USER_PROCESS_PARAMETERS>(),
    ] {
        let field = address.checked_add(offset)?;
        let mut count = 0;
        unsafe {
            ReadProcessMemory(
                *process,
                field as _,
                (&raw mut address).cast(),
                size_of::<usize>(),
                Some(&mut count),
            )
            .ok()?;
        }
        if count != size_of::<usize>() || address == 0 {
            return None;
        }
    }
    let home = read_home(*process, address)?;
    Some((path, home))
}

fn read_home(process: HANDLE, base: usize) -> Option<PathBuf> {
    const LIMIT: usize = 64 * 1024;
    let mut field = HomeField::default();
    let mut chunk = [0u16; 2048];
    let mut used = 0;
    while used < LIMIT {
        let address = base.checked_add(used * 2)?;
        let mut region = MEMORY_BASIC_INFORMATION::default();
        let size = size_of::<MEMORY_BASIC_INFORMATION>();
        let written = unsafe { VirtualQueryEx(process, Some(address as _), &mut region, size) };
        if written != size
            || region.State != MEM_COMMIT
            || region.Protect.contains(PAGE_GUARD)
            || region.Protect.contains(PAGE_NOACCESS)
        {
            return None;
        }
        let end = (region.BaseAddress as usize).checked_add(region.RegionSize)?;
        let words = (end.checked_sub(address)? / 2)
            .min(chunk.len())
            .min(LIMIT - used);
        if words == 0 {
            return None;
        }
        let mut count = 0;
        unsafe {
            ReadProcessMemory(
                process,
                address as _,
                chunk.as_mut_ptr().cast(),
                words * 2,
                Some(&mut count),
            )
            .ok()?;
        }
        if count != words * 2 {
            return None;
        }
        let finished = field.feed(&chunk[..words]);
        chunk.fill(0);
        if finished {
            return field.path(|| std::env::var_os("USERPROFILE").map(PathBuf::from));
        }
        used += words;
    }
    None
}

// Keep only characters of the matching path. Other environment values never
// become Strings or cross the boundary of the small, bounded read buffer.
#[derive(Default)]
struct HomeField {
    pos: usize,
    previous_zero: bool,
    skip: bool,
    value: Option<Vec<u16>>,
}

impl HomeField {
    fn feed(&mut self, chunk: &[u16]) -> bool {
        const KEY: &[u8] = b"CODEX_HOME=";
        for &c in chunk {
            if c == 0 {
                if self.previous_zero {
                    return true;
                }
                self.previous_zero = true;
                self.skip = self.value.is_some();
                self.pos = 0;
                continue;
            }
            self.previous_zero = false;
            if !self.skip {
                if let Some(&expected) = KEY.get(self.pos) {
                    self.skip =
                        !matches!(u8::try_from(c),Ok(byte) if byte.eq_ignore_ascii_case(&expected));
                    if self.pos + 1 == KEY.len() && !self.skip {
                        self.value = Some(Vec::new());
                    }
                } else if let Some(path) = self.value.as_mut() {
                    path.push(c);
                }
            }
            self.pos += 1;
        }
        false
    }

    fn path(self, profile: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
        let home = match self.value {
            Some(raw) => PathBuf::from(String::from_utf16(&raw).ok()?),
            None => profile()?.join(".codex"),
        };
        home.is_absolute().then_some(home)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_key_and_utf16_path_can_cross_chunks() {
        let mut field = HomeField::default();
        let block: Vec<_> = "FOO=ignored\0coDex_home=C:\\测试\\🐉\0CODEX_HOME_SUFFIX=ignored\0\0"
            .encode_utf16()
            .collect();
        for c in &block[..block.len() - 1] {
            assert!(!field.feed(&[*c]));
        }
        assert!(field.feed(&[0]));
        assert_eq!(field.path(|| None), Some(PathBuf::from(r"C:\测试\🐉")));
    }

    #[test]
    fn absent_key_uses_profile_but_relative_or_truncated_data_never_alias_default() {
        let profile = || Some(PathBuf::from(r"C:\Example"));
        let mut normal = HomeField::default();
        assert!(normal.feed(&"OTHER_CODEX_HOME=x\0\0".encode_utf16().collect::<Vec<_>>()));
        assert_eq!(
            normal.path(profile),
            Some(PathBuf::from(r"C:\Example\.codex"))
        );
        let mut incomplete = HomeField::default();
        assert!(!incomplete.feed(&"CODEX_HOME=C:\\Other\0".encode_utf16().collect::<Vec<_>>()));
        let mut relative = HomeField::default();
        assert!(relative.feed(&"CODEX_HOME=relative\0\0".encode_utf16().collect::<Vec<_>>()));
        assert!(relative.path(profile).is_none());
    }
}
