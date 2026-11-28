//! Token bridge: ask the in-process `dsh-tray-bridge` plugin for a login URL.
//!
//! A service the tray did not start keeps its token to itself; stdout belongs
//! to whoever launched it. The bridge plugin writes a pointer without a token
//! (`%USERPROFILE%\dsh-tray\<pid>.json`) and answers one question over
//! `\\.\pipe\dsh-tray-bridge-v1-<pid>`: the current authenticated URL. The URL
//! is validated here before it is used, and never logged.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

use crate::dsh::discover::DshInstance;
use crate::dsh::token;
use crate::paths;

const PROTOCOL: u64 = 1;
const PIPE_PREFIX: &str = r"\\.\pipe\dsh-tray-bridge-v1-";
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_POINTER: u64 = 4 * 1024;

/// What the plugin publishes for one service process. No token lives here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointer {
    pub pid: u32,
    pub port: u16,
    pub pipe: String,
}

pub fn pointer_dir() -> PathBuf {
    paths::user_home().join("dsh-tray")
}

/// The token URL of `instance`, when its bridge answers within the deadline.
pub fn session_url(instance: &DshInstance) -> Option<String> {
    let pointer = find_pointer(&pointer_dir(), instance)?;
    let url = ask(&pointer.pipe, instance)?;
    token::url_matches(&url, instance.port).then_some(url)
}

/// Pick the pointer that describes exactly this instance.
pub fn find_pointer(dir: &Path, instance: &DshInstance) -> Option<Pointer> {
    let expected_pipe = format!("{PIPE_PREFIX}{}", instance.pid);
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if entry.path().extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if entry.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX) > MAX_POINTER {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Some(pointer) = parse_pointer(&text, instance, &expected_pipe) {
            return Some(pointer);
        }
    }
    None
}

fn parse_pointer(text: &str, instance: &DshInstance, expected_pipe: &str) -> Option<Pointer> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v")?.as_u64()? != PROTOCOL {
        return None;
    }
    let pid = u32::try_from(value.get("pid")?.as_u64()?).ok()?;
    if pid != instance.pid {
        return None;
    }
    let port = u16::try_from(value.get("port")?.as_u64()?).ok()?;
    if port != instance.port {
        return None;
    }
    let pipe = value.get("pipe")?.as_str()?;
    if pipe != expected_pipe {
        return None;
    }
    Some(Pointer {
        pid,
        port,
        pipe: pipe.to_string(),
    })
}

/// Named pipes block in `CreateFile`, so the whole exchange runs off the UI thread.
fn ask(pipe: &str, instance: &DshInstance) -> Option<String> {
    let (sender, receiver) = mpsc::channel();
    let pipe = pipe.to_string();
    let pid = instance.pid;
    let port = instance.port;
    std::thread::Builder::new()
        .name("dsh-tray-bridge".to_string())
        .spawn(move || {
            let _ = sender.send(request(&pipe, pid, port));
        })
        .ok()?;
    receiver.recv_timeout(QUERY_TIMEOUT).ok().flatten()
}

fn request(pipe: &str, pid: u32, port: u16) -> Option<String> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)
        .ok()?;
    file.write_all(format!("{{\"v\":{PROTOCOL},\"cmd\":\"session\"}}\n").as_bytes())
        .ok()?;
    file.flush().ok()?;
    let mut line = String::new();
    BufReader::new(file).read_line(&mut line).ok()?;
    parse_reply(line.trim(), pid, port)
}

fn parse_reply(line: &str, pid: u32, port: u16) -> Option<String> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("v")?.as_u64()? != PROTOCOL || !value.get("ok")?.as_bool()? {
        return None;
    }
    if value.get("pid")?.as_u64()? != u64::from(pid) {
        return None;
    }
    if value.get("port")?.as_u64()? != u64::from(port) {
        return None;
    }
    value.get("url")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(pid: u32, port: u16) -> DshInstance {
        DshInstance {
            pid,
            port,
            created: None,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("dsh-tray-bridge-tests")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    const GOOD: &str = r#"{"v":1,"pid":4242,"port":3080,
        "pipe":"\\\\.\\pipe\\dsh-tray-bridge-v1-4242",
        "startedAt":"2026-11-28T12:00:00.000Z"}"#;

    #[test]
    fn accepts_the_matching_pointer_only() {
        let dir = temp_dir("accepts");
        std::fs::write(dir.join("4242.json"), GOOD).expect("write");
        std::fs::write(dir.join("other.txt"), GOOD).expect("write");
        std::fs::write(dir.join("7.json"), GOOD).expect("write");
        let found = find_pointer(&dir, &instance(4242, 3080)).expect("pointer");
        assert_eq!(found.pid, 4242);
        assert_eq!(found.port, 3080);
        assert_eq!(found.pipe, r"\\.\pipe\dsh-tray-bridge-v1-4242");
        assert!(find_pointer(&dir, &instance(4242, 3081)).is_none());
        assert!(find_pointer(&dir, &instance(4243, 3080)).is_none());
        assert!(find_pointer(&dir, &instance(999, 3080)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_foreign_pipes_and_versions() {
        let target = instance(4242, 3080);
        let expected = format!("{PIPE_PREFIX}4242");
        let ok = parse_pointer(GOOD, &target, &expected).expect("pointer");
        assert_eq!(ok.pid, 4242);

        let foreign = GOOD.replace("bridge-v1-4242", "control-v1-4242");
        assert!(parse_pointer(&foreign, &target, &expected).is_none());

        let version = GOOD.replace("\"v\":1", "\"v\":2");
        assert!(parse_pointer(&version, &target, &expected).is_none());

        let port = GOOD.replace("\"port\":3080", "\"port\":3081");
        assert!(parse_pointer(&port, &target, &expected).is_none());

        assert!(parse_pointer("not json", &target, &expected).is_none());
    }

    #[test]
    fn accepts_only_a_matching_session_reply() {
        let url = "http://127.0.0.1:3080/?token=abc";
        let reply = format!(r#"{{"v":1,"ok":true,"pid":4242,"port":3080,"url":"{url}"}}"#);
        assert_eq!(parse_reply(&reply, 4242, 3080).as_deref(), Some(url));
        assert!(parse_reply(&reply, 4243, 3080).is_none());
        assert!(parse_reply(&reply, 4242, 3081).is_none());

        let failed = r#"{"v":1,"ok":false,"error":"no login token available"}"#;
        assert!(parse_reply(failed, 4242, 3080).is_none());
        assert!(parse_reply("{}", 4242, 3080).is_none());
    }

    #[test]
    fn the_reply_url_must_stay_on_the_instance_port() {
        let instance = instance(4242, 3080);
        assert!(token::url_matches(
            "http://127.0.0.1:3080/?token=abc",
            instance.port
        ));
        assert!(!token::url_matches(
            "http://127.0.0.1:3081/?token=abc",
            instance.port
        ));
    }
}
