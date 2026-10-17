//! Single-instance guard: a named mutex held for the lifetime of the process.
//!
//! The name includes the DSH home and profile, so isolated environments can run
//! one tray each without fighting over the same guard.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, SetLastError,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

static HANDLE: AtomicIsize = AtomicIsize::new(0);

/// `true` when this process owns the guard, `false` when another one already
/// holds it (the caller should exit quietly).
pub fn acquire(name: &str) -> bool {
    if HANDLE.load(Ordering::SeqCst) != 0 {
        return true;
    }
    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        // `CreateMutexW` leaves the last error untouched when it creates the
        // mutex, so a stale `ERROR_ALREADY_EXISTS` would make the first instance
        // act like a second one.
        SetLastError(0);
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if handle.is_null() {
            return true;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            return false;
        }
        HANDLE.store(handle as isize, Ordering::SeqCst);
    }
    true
}
