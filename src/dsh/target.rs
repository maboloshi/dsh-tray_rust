//! Resolve which `node.exe` + `bin.js` + `DSH_HOME` the tray should launch.
//!
//! Order: explicit config, then dshvm's active pointer, then the npm global
//! install, then the npx cache. The `.cmd`/`.ps1` shims are never executed.

use std::path::PathBuf;

use crate::i18n::{self, Lang};
use crate::paths;
use crate::settings::Settings;

#[derive(Clone, Debug)]
pub struct DshTarget {
    pub node: String,
    pub bin: PathBuf,
    pub profile: String,
    pub home: Option<PathBuf>,
    pub version: Option<String>,
}

/// The profile name actually used after defaulting (`""` means `web`).
pub fn profile(settings: &Settings) -> String {
    match settings.dsh.profile.trim() {
        "" => "web".to_string(),
        profile => profile.to_string(),
    }
}

/// The `DSH_HOME` the tray would set: explicit config, else dshvm's
/// `active-data.txt`, else `None` (inherit the environment).
pub fn resolved_home(settings: &Settings) -> Option<PathBuf> {
    match settings.dsh.home.trim() {
        "" => dshvm_active_home(),
        home => Some(PathBuf::from(paths::expand(home))),
    }
}

/// The directory "Open DSH home" should open, resolving dshvm's pointer.
pub fn home_or_default(settings: &Settings) -> PathBuf {
    resolved_home(settings).unwrap_or_else(paths::dsh_home)
}

pub fn resolve(settings: &Settings, lang: Lang) -> Result<DshTarget, String> {
    let profile = profile(settings);
    let node = match settings.dsh.node.trim() {
        "" => "node.exe".to_string(),
        node => paths::expand(node),
    };
    let bin = match settings.dsh.command.trim() {
        "" => discover_bin(),
        command => Some(PathBuf::from(paths::expand(command))),
    }
    .ok_or_else(|| i18n::t(lang).err_bin_missing.to_string())?;
    if !bin.is_file() {
        return Err(i18n::t(lang)
            .err_bin_not_file
            .replace("{path}", &bin.display().to_string()));
    }
    Ok(DshTarget {
        node,
        bin,
        profile,
        home: resolved_home(settings),
        version: dshvm_active_version(),
    })
}

fn discover_bin() -> Option<PathBuf> {
    dshvm_current_bin().or_else(npm_global_bin)
}

fn dshvm_current_bin() -> Option<PathBuf> {
    let path = paths::dshvm_home().join("current-bin.txt");
    read_trim(&path).map(PathBuf::from).filter(|p| p.is_file())
}

fn dshvm_active_home() -> Option<PathBuf> {
    let path = paths::dshvm_home().join("active-data.txt");
    read_trim(&path)
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

fn dshvm_active_version() -> Option<String> {
    let path = paths::dshvm_home().join("active.txt");
    read_trim(&path)
}

fn npm_global_bin() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(
            PathBuf::from(appdata)
                .join("npm")
                .join("node_modules")
                .join("@deepseek-ai")
                .join("dsh")
                .join("lib")
                .join("bin.js"),
        );
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let npx = PathBuf::from(local).join("npm-cache").join("_npx");
        if let Ok(entries) = std::fs::read_dir(npx) {
            for entry in entries.flatten() {
                candidates.push(
                    entry
                        .path()
                        .join("node_modules")
                        .join("@deepseek-ai")
                        .join("dsh")
                        .join("lib")
                        .join("bin.js"),
                );
            }
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn read_trim(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value = text.trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_trim_ignores_empty_files() {
        let dir = std::env::temp_dir().join("dsh-tray-test-target");
        std::fs::create_dir_all(&dir).expect("temp dir");
        let empty = dir.join("empty.txt");
        std::fs::write(&empty, "  \n").expect("write");
        assert_eq!(read_trim(&empty), None);
        let value = dir.join("value.txt");
        std::fs::write(&value, "0.2.1-rc.2\n").expect("write");
        assert_eq!(read_trim(&value).as_deref(), Some("0.2.1-rc.2"));
    }

    #[test]
    fn profile_defaults_to_web() {
        let mut settings = Settings::default();
        settings.dsh.profile = "  ".to_string();
        assert_eq!(profile(&settings), "web");
        settings.dsh.profile = "tui".to_string();
        assert_eq!(profile(&settings), "tui");
    }
}
