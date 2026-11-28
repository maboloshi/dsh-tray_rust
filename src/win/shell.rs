//! `ShellExecuteW` helper: open a URL or a path with the default application.

use std::path::Path;
use std::ptr;

use windows_sys::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// ShellExecute's documented success threshold: values above it are an
/// `HINSTANCE`, values at or below it are `SE_ERR_*` codes.
const SE_ERR_LAST: isize = 32;
/// Windows' generic "choose an app" stand-in, registered for extensions that
/// have no real handler. Opening through it only shows the picker.
const PICKER: &str = "OpenWith.exe";

/// Open `target` with its default handler, reporting a missing handler instead
/// of failing silently.
pub fn open(target: &str) -> Result<(), String> {
    execute(target, ptr::null())
}

/// Open `target` with an explicit program. Used to fall back to a text editor
/// when the file extension has no (working) association.
pub fn open_with(program: &str, target: &str) -> Result<(), String> {
    let parameters = wide(&format!("\"{target}\""));
    execute(program, parameters.as_ptr())
}

/// Open a text file with its registered handler, or with `fallback` when the
/// extension only resolves to the shell's "choose an app" picker. A picker
/// counts as success to `ShellExecuteW` yet opens no editor, which looks like
/// nothing happened.
pub fn open_text(target: &str, fallback: &str) -> Result<(), String> {
    let picker_only = associated_program(target).is_none_or(|program| is_picker(&program));
    if picker_only {
        return open_with(fallback, target);
    }
    open(target).or_else(|_| open_with(fallback, target))
}

fn is_picker(program: &str) -> bool {
    Path::new(program)
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(PICKER))
}

/// The executable Windows would use to open `target`, as registered for its
/// extension.
fn associated_program(target: &str) -> Option<String> {
    let extension = Path::new(target).extension()?.to_str()?;
    let assoc = wide(&format!(".{extension}"));
    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            assoc.as_ptr(),
            ptr::null(),
            buffer.as_mut_ptr(),
            &mut length,
        )
    };
    if result < 0 || length == 0 {
        return None;
    }
    let text = &buffer[..(length as usize).saturating_sub(1)];
    Some(String::from_utf16_lossy(text))
}

fn execute(file: &str, parameters: *const u16) -> Result<(), String> {
    let operation = wide("open");
    let file = wide(file);
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters,
            ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if result > SE_ERR_LAST {
        Ok(())
    } else {
        Err(format!("ShellExecuteW returned {result}"))
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_generic_picker_counts_as_no_handler() {
        assert!(is_picker(r"C:\WINDOWS\system32\OpenWith.exe"));
        assert!(is_picker(r"C:\WINDOWS\system32\openwith.exe"));
        assert!(!is_picker(r"C:\Windows\notepad.exe"));
        assert!(!is_picker(r"C:\Program Files\Microsoft VS Code\Code.exe"));
    }
}
