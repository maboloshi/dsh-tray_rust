//! Locate dshvm and read its version registry without a PowerShell shim.
//!
//! dshvm is a Node CLI. We always run `node dshvm.js ...` directly, so the
//! tray never depends on `pwsh`, `.cmd` or execution policy.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::dsh::semver;
use crate::paths;
use crate::settings::Settings;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug)]
pub struct Dshvm {
    pub node: PathBuf,
    pub js: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    pub active: Option<String>,
    pub versions: Vec<String>,
}

impl Dshvm {
    /// Find `node.exe` + `dshvm.js` without invoking a shell shim.
    pub fn discover(settings: &Settings) -> Option<Self> {
        let explicit_node = match settings.dsh.node.trim() {
            "" => None,
            node => Some(PathBuf::from(paths::expand(node))),
        };
        let node = explicit_node
            .clone()
            .or_else(node_on_path)
            .unwrap_or_else(|| PathBuf::from("node.exe"));
        let js = find_dshvm_js(Some(&node))?;
        Some(Self { node, js })
    }

    pub fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.node);
        command
            .arg(&self.js)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        command
    }

    /// Switch the active version. Fast enough to run on the menu thread.
    pub fn switch(&self, version: &str) -> Result<(), String> {
        let output = self
            .command(&["use", version])
            .output()
            .map_err(|error| format!("cannot run dshvm: {error}"))?;
        if output.status.success() {
            return Ok(());
        }
        Err(command_error("dshvm use", &output))
    }
}

/// Read `versions.json` and `active.txt`; newest first.
pub fn read_installed() -> Installed {
    let home = paths::dshvm_home();
    let active = read_trim(&home.join("active.txt"));
    let mut versions = Vec::new();
    if let Ok(text) = std::fs::read_to_string(home.join("versions.json")) {
        if let Ok(Value::Object(entries)) = serde_json::from_str::<Value>(&text) {
            for (version, entry) in entries {
                let bin = entry.get("bin").and_then(Value::as_str);
                if bin.is_none_or(|bin| Path::new(bin).is_file()) {
                    versions.push(version);
                }
            }
        }
    }
    versions
        .sort_by(|left, right| semver::compare(right, left).unwrap_or(std::cmp::Ordering::Equal));
    Installed { active, versions }
}

fn command_error(action: &str, output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    let detail: String = detail.chars().take(600).collect();
    if detail.is_empty() {
        format!("{action} failed with {:?}", output.status.code())
    } else {
        format!("{action} failed with {:?}: {detail}", output.status.code())
    }
}

fn node_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join("node.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_dshvm_js(node: Option<&Path>) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Some(parent) = node.and_then(Path::parent) {
        roots.push(parent.to_path_buf());
    }
    if let Some(path) = std::env::var_os("PATH") {
        roots.extend(std::env::split_paths(&path));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        roots.push(PathBuf::from(appdata).join("npm"));
    }

    let relative = Path::new("node_modules")
        .join("@dsh-so")
        .join("dshvm")
        .join("bin")
        .join("dshvm.js");
    roots
        .into_iter()
        .map(|root| root.join(&relative))
        .find(|candidate| candidate.is_file())
}

fn read_trim(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value = text.trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}
