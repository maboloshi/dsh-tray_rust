//! The service left running by "exit tray (keep service)".
//!
//! Adopting a dsh the tray did not start is opt-in (`dsh.allow_external`), but
//! the tray's own service outlives the tray on that exit path. A token-free
//! record of `pid + creation time + port` lets the next tray instance recognize
//! exactly that process and adopt it anyway. The record is consumed on read, so
//! a later tray never inherits a claim by accident.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::dsh::discover::DshInstance;
use crate::paths;

const PROTOCOL: u64 = 1;

/// A service a previous tray left running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeftRunning {
    pub pid: u32,
    pub port: u16,
    pub created: Option<u64>,
}

impl LeftRunning {
    /// The same process on the same port. A recycled pid would have a different
    /// creation time, so it must not match.
    pub fn matches(&self, instance: &DshInstance) -> bool {
        self.pid == instance.pid
            && self.port == instance.port
            && self.created.is_some()
            && self.created == instance.created
    }
}

fn default_path() -> PathBuf {
    paths::local_dir().join("left-running.json")
}

/// Remember `instance` as the tray's own service before the tray exits.
pub fn remember(instance: &DshInstance) {
    let _ = remember_at(&default_path(), instance);
}

/// Consume the record, if any. A stale record must not survive a later launch:
/// the process it named is gone, or the port now belongs to someone else.
pub fn take() -> Option<LeftRunning> {
    take_from(&default_path())
}

/// Drop the record; the tray is exiting without a service to hand over.
pub fn forget() {
    let _ = std::fs::remove_file(default_path());
}

fn remember_at(path: &Path, instance: &DshInstance) -> Result<(), String> {
    let created = instance
        .created
        .ok_or_else(|| "no process creation time".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = json!({
        "v": PROTOCOL,
        "pid": instance.pid,
        "port": instance.port,
        "created": created,
    })
    .to_string();
    std::fs::write(path, text).map_err(|error| error.to_string())
}

fn take_from(path: &Path) -> Option<LeftRunning> {
    let text = std::fs::read_to_string(path).ok()?;
    let _ = std::fs::remove_file(path);
    parse(&text)
}

fn parse(text: &str) -> Option<LeftRunning> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v")?.as_u64()? != PROTOCOL {
        return None;
    }
    Some(LeftRunning {
        pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?,
        port: u16::try_from(value.get("port")?.as_u64()?).ok()?,
        created: value.get("created").and_then(Value::as_u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("dsh-tray-left-running-tests");
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join(name)
    }

    fn instance(pid: u32, port: u16, created: Option<u64>) -> DshInstance {
        DshInstance { pid, port, created }
    }

    #[test]
    fn the_record_is_single_use() {
        let path = temp_path("roundtrip.json");
        let _ = std::fs::remove_file(&path);
        let saved = instance(4242, 3080, Some(111));
        remember_at(&path, &saved).expect("remember");

        let left = take_from(&path).expect("record");
        assert_eq!(
            left,
            LeftRunning {
                pid: 4242,
                port: 3080,
                created: Some(111)
            }
        );
        assert!(take_from(&path).is_none(), "record must not be reused");
    }

    #[test]
    fn only_the_same_process_and_port_match() {
        let left = LeftRunning {
            pid: 4242,
            port: 3080,
            created: Some(111),
        };
        assert!(left.matches(&instance(4242, 3080, Some(111))));
        assert!(!left.matches(&instance(4243, 3080, Some(111))));
        assert!(!left.matches(&instance(4242, 3081, Some(111))));
        assert!(!left.matches(&instance(4242, 3080, Some(112))));
        assert!(!left.matches(&instance(4242, 3080, None)));
    }

    #[test]
    fn a_broken_record_is_dropped() {
        for text in ["not json", r#"{"v":2,"pid":1,"port":2,"created":3}"#, "{}"] {
            let path = temp_path("broken.json");
            let _ = std::fs::remove_file(&path);
            std::fs::write(&path, text).expect("write");
            assert!(take_from(&path).is_none(), "{text}");
            assert!(!path.exists(), "broken record must be removed");
        }
    }

    #[test]
    fn a_process_without_creation_time_is_not_recorded() {
        let path = temp_path("no-created.json");
        let _ = std::fs::remove_file(&path);
        assert!(remember_at(&path, &instance(4242, 3080, None)).is_err());
        assert!(!path.exists());
    }
}
