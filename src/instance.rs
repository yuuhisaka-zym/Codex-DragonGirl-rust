//! The file lock owns exclusivity. A session-local auto-reset event coalesces
//! manual relaunches, including ones arriving while the first WebView starts.
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
    },
};

pub struct Wake(HANDLE);
impl Wake {
    pub fn new() -> Result<Self> {
        Self::named(w!("Local\\DragonGirlRust.Desktop.Open.v1"))
    }
    pub(crate) fn named(name: PCWSTR) -> Result<Self> {
        unsafe { CreateEventW(None, false, false, name).map(Self) }
    }
    pub fn pending(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
    pub fn signal(&self) -> Result<()> {
        unsafe { SetEvent(self.0) }
    }
}
impl Drop for Wake {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[test]
fn manual_relaunch_coalesces_and_resets_without_touching_real_instance() {
    let name =
        windows::core::HSTRING::from(format!("Local\\DragonGirlRust.Test.{}", std::process::id()));
    let first = Wake::named(PCWSTR(name.as_ptr())).unwrap();
    let second = Wake::named(PCWSTR(name.as_ptr())).unwrap();
    assert!(!first.pending());
    second.signal().unwrap();
    second.signal().unwrap();
    drop(second);
    assert!(first.pending());
    assert!(!first.pending());
}
