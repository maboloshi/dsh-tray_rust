//! Auto-start through the per-user `Run` key (no elevation prompt).

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "dsh-tray";

pub fn is_enabled() -> bool {
    let registered = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .ok();
    // A value that is there but names another file says nothing about *this*
    // program: the entry survives the executable being moved or replaced, and the
    // menu item would then promise a start that never happens.
    registered.is_some_and(|value| matches_current_exe(&value))
}

fn matches_current_exe(registered: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return true;
    };
    let quoted = format!("\"{}\"", exe.display());
    registered.trim().eq_ignore_ascii_case(&quoted)
}

pub fn set(enabled: bool) -> Result<(), String> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_SET_VALUE)
        .map_err(|error| format!("打开 Run 注册表失败：{error}"))?;
    if enabled {
        let exe =
            std::env::current_exe().map_err(|error| format!("读取当前 exe 路径失败：{error}"))?;
        key.set_value(VALUE_NAME, &format!("\"{}\"", exe.display()))
            .map_err(|error| format!("写入开机自启失败：{error}"))?;
    } else {
        match key.delete_value(VALUE_NAME) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("删除开机自启失败：{error}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_executable_counts_as_registered() {
        let exe = std::env::current_exe().expect("test executable path");
        let ours = format!("\"{}\"", exe.display());
        assert!(matches_current_exe(&ours));
        assert!(matches_current_exe(&ours.to_uppercase()));
        assert!(matches_current_exe(&format!("{ours}  ")));
        assert!(!matches_current_exe(r#""D:\elsewhere\dsh-tray.exe""#));
        assert!(!matches_current_exe(""));
    }
}
