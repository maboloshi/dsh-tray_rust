//! Filesystem locations and `%NAME%` expansion.

use std::path::PathBuf;

/// Directory containing the running executable.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe_dir().join("data"))
        .join("dsh-tray")
}

pub fn local_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe_dir().join("data"))
        .join("dsh-tray")
}

pub fn log_dir() -> PathBuf {
    local_dir().join("logs")
}

pub fn user_home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
}

pub fn dsh_home() -> PathBuf {
    user_home().join(".dsh")
}

pub fn dshvm_home() -> PathBuf {
    std::env::var_os("DSHVM_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".dsh-versions")
        })
}

/// `tray.yml` in the executable directory wins when it exists and is not empty;
/// otherwise `%APPDATA%\dsh-tray\tray.yml`.
pub fn config_path() -> PathBuf {
    let portable = exe_dir().join("tray.yml");
    if portable
        .metadata()
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
    {
        return portable;
    }
    appdata_dir().join("tray.yml")
}

/// Expand `%NAME%` against the process environment, cmd-style. Unknown names are
/// left verbatim so a typo stays visible instead of silently becoming empty.
pub fn expand(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            rest = after;
            continue;
        };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) if !name.is_empty() => out.push_str(&value),
            _ => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_keeps_unknown_names_verbatim() {
        assert_eq!(expand("no names here"), "no names here");
        assert_eq!(
            expand("%DEFINITELY_NOT_SET_1234%"),
            "%DEFINITELY_NOT_SET_1234%"
        );
        assert_eq!(expand("a%%b"), "a%%b");
    }
}
