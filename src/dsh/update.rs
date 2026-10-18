//! npm dist-tag checks and dshvm installs.
//!
//! Tags are cached for 24 hours under `%LOCALAPPDATA%\dsh-tray\update.json`.
//! Installs run `dshvm install` then `dshvm use` through its Node entrypoint.

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};

use crate::dsh::semver;
use crate::dsh::versions::Dshvm;
use crate::settings::UpdateChannel;

pub const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const REGISTRY_HOST: &str = "registry.npmjs.org";
const REGISTRY_PATH: &str = "/-/package/@deepseek-ai/dsh/dist-tags";
const HTTP_TIMEOUT_MS: i32 = 4_000;
const MAX_BODY: usize = 64 * 1024;
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
const USE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagInfo {
    pub latest: Option<String>,
    pub next: Option<String>,
    pub alpha: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedTags {
    pub checked_at: u64,
    pub tags: TagInfo,
}

pub fn cache_path() -> PathBuf {
    crate::paths::local_dir().join("update.json")
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub fn load_cache() -> Option<CachedTags> {
    let text = std::fs::read_to_string(cache_path()).ok()?;
    parse_cache(&text)
}

pub fn is_fresh(cached: &CachedTags) -> bool {
    now_secs().saturating_sub(cached.checked_at) < CACHE_TTL.as_secs()
}

/// Fetch tags from npm and persist the cache. Errors never include the cache.
pub fn check() -> Result<CachedTags, String> {
    let tags = fetch_tags()?;
    let cached = CachedTags {
        checked_at: now_secs(),
        tags,
    };
    let _ = save_cache(&cached);
    Ok(cached)
}

pub fn save_cache(cached: &CachedTags) -> Result<(), String> {
    let value = json!({
        "checked_at": cached.checked_at,
        "tags": {
            "latest": cached.tags.latest,
            "next": cached.tags.next,
            "alpha": cached.tags.alpha,
        }
    });
    let text = serde_json::to_vec(&value).map_err(|_| "cannot encode update cache".to_string())?;
    let path = cache_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "cannot create update cache".to_string())?;
    }
    std::fs::write(&path, text).map_err(|_| "cannot write update cache".to_string())
}

pub fn parse_cache(text: &str) -> Option<CachedTags> {
    let value: Value = serde_json::from_str(text).ok()?;
    let checked_at = value.get("checked_at")?.as_u64()?;
    let tags = parse_tags(value.get("tags")?)?;
    Some(CachedTags { checked_at, tags })
}

pub fn parse_tags(value: &Value) -> Option<TagInfo> {
    let tags = TagInfo {
        latest: value
            .get("latest")
            .and_then(Value::as_str)
            .map(str::to_string),
        next: value
            .get("next")
            .and_then(Value::as_str)
            .map(str::to_string),
        alpha: value
            .get("alpha")
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    (tags.latest.is_some() || tags.next.is_some() || tags.alpha.is_some()).then_some(tags)
}

/// The version a channel selects, before the "only upgrade" check.
pub fn target_for_channel(tags: &TagInfo, channel: UpdateChannel) -> Option<String> {
    match channel {
        UpdateChannel::Latest => tags.latest.clone(),
        UpdateChannel::Next => tags.next.clone(),
        UpdateChannel::Pinned => None,
        UpdateChannel::Newest => [&tags.latest, &tags.next, &tags.alpha]
            .into_iter()
            .flatten()
            .filter(|version| semver::parse(version).is_some())
            .max_by(|left, right| semver::compare(left, right).unwrap_or(std::cmp::Ordering::Equal))
            .cloned(),
    }
}

/// A candidate only when it is strictly newer than the active version.
pub fn upgrade_target(
    active: Option<&str>,
    tags: &TagInfo,
    channel: UpdateChannel,
) -> Option<String> {
    let target = target_for_channel(tags, channel)?;
    match active {
        Some(active) if !semver::is_newer(&target, active) => None,
        Some(_) => Some(target),
        None => Some(target),
    }
}

/// Run `dshvm install <version>` followed by `dshvm use <version>`.
pub fn install_and_switch(dshvm: &Dshvm, version: &str, log_path: &Path) -> Result<(), String> {
    run_logged(dshvm, &["install", version], log_path, INSTALL_TIMEOUT)?;
    run_logged(dshvm, &["use", version], log_path, USE_TIMEOUT)?;
    Ok(())
}

fn run_logged(
    dshvm: &Dshvm,
    arguments: &[&str],
    log_path: &Path,
    timeout: Duration,
) -> Result<(), String> {
    if let Some(parent) = log_path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "cannot create update log".to_string())?;
    }
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|_| "cannot open update log".to_string())?;
    let _ = writeln!(log, "=== dshvm {} ===", arguments.join(" "));
    let stdout = log
        .try_clone()
        .map_err(|_| "cannot clone update log".to_string())?;
    let stderr = log
        .try_clone()
        .map_err(|_| "cannot clone update log".to_string())?;

    let mut command = dshvm.command(arguments);
    command.stdout(stdout).stderr(stderr);
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot run dshvm: {error}"))?;
    let deadline = SystemTime::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    let _ = writeln!(log, "=== ok ===");
                    return Ok(());
                }
                let _ = writeln!(log, "=== failed: {:?} ===", status.code());
                return Err(format!(
                    "dshvm {} failed with {:?}",
                    arguments.first().copied().unwrap_or("command"),
                    status.code()
                ));
            }
            Ok(None) => {
                if SystemTime::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = writeln!(log, "=== timeout ===");
                    return Err("dshvm timed out".to_string());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => {
                let _ = writeln!(log, "=== wait failed: {error} ===");
                return Err(format!("cannot wait for dshvm: {error}"));
            }
        }
    }
}

fn fetch_tags() -> Result<TagInfo, String> {
    unsafe {
        let Some(session) = Handle::new(WinHttpOpen(
            wide("dsh-tray/0.1").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )) else {
            return Err("cannot open WinHTTP session".to_string());
        };
        WinHttpSetTimeouts(
            session.raw(),
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS * 2,
        );
        let Some(connect) = Handle::new(WinHttpConnect(
            session.raw(),
            wide(REGISTRY_HOST).as_ptr(),
            443,
            0,
        )) else {
            return Err("cannot connect to the npm registry".to_string());
        };
        let Some(request) = Handle::new(WinHttpOpenRequest(
            connect.raw(),
            wide("GET").as_ptr(),
            wide(REGISTRY_PATH).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )) else {
            return Err("cannot create the registry request".to_string());
        };
        if WinHttpSendRequest(request.raw(), ptr::null(), 0, ptr::null(), 0, 0, 0) == 0 {
            return Err("cannot send the registry request".to_string());
        }
        if WinHttpReceiveResponse(request.raw(), ptr::null_mut()) == 0 {
            return Err("cannot read the registry response".to_string());
        }
        if query_status(request.raw()) != Some(200) {
            return Err("npm registry returned a non-200 response".to_string());
        }
        let body = read_body(request.raw());
        let value: Value = serde_json::from_slice(&body)
            .map_err(|_| "npm registry returned invalid JSON".to_string())?;
        parse_tags(&value).ok_or_else(|| "npm registry returned no dist-tags".to_string())
    }
}

fn query_status(request: *mut c_void) -> Option<u32> {
    let mut status = 0u32;
    let mut length = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut length,
            ptr::null_mut(),
        )
    };
    (ok != 0).then_some(status)
}

fn read_body(request: *mut c_void) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let mut available = 0u32;
        let ok = unsafe { WinHttpQueryDataAvailable(request, &mut available) };
        if ok == 0 || available == 0 {
            break;
        }
        let take = (available as usize).min(MAX_BODY.saturating_sub(body.len()));
        if take == 0 {
            break;
        }
        let mut chunk = vec![0u8; take];
        let mut read = 0u32;
        let ok = unsafe {
            WinHttpReadData(
                request,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if ok == 0 || read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    body
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags() -> TagInfo {
        TagInfo {
            latest: Some("0.2.0-rc.2".to_string()),
            next: Some("0.2.1-rc.2".to_string()),
            alpha: Some("0.2.1-alpha.5".to_string()),
        }
    }

    #[test]
    fn newest_includes_alpha_but_orders_by_semver() {
        assert_eq!(
            target_for_channel(&tags(), UpdateChannel::Newest).as_deref(),
            Some("0.2.1-rc.2")
        );
        assert_eq!(
            target_for_channel(&tags(), UpdateChannel::Latest).as_deref(),
            Some("0.2.0-rc.2")
        );
        assert_eq!(target_for_channel(&tags(), UpdateChannel::Pinned), None);
    }

    #[test]
    fn upgrades_are_strictly_newer() {
        assert_eq!(
            upgrade_target(Some("0.2.0"), &tags(), UpdateChannel::Next).as_deref(),
            Some("0.2.1-rc.2")
        );
        assert_eq!(
            upgrade_target(Some("0.2.1-rc.2"), &tags(), UpdateChannel::Next),
            None
        );
        assert_eq!(
            upgrade_target(Some("0.2.1-rc.2"), &tags(), UpdateChannel::Newest),
            None
        );
    }

    #[test]
    fn cache_round_trips() {
        let cached = CachedTags {
            checked_at: 1234,
            tags: tags(),
        };
        let text = serde_json::to_string(&json!({
            "checked_at": cached.checked_at,
            "tags": {
                "latest": cached.tags.latest,
                "next": cached.tags.next,
                "alpha": cached.tags.alpha,
            }
        }))
        .expect("json");
        assert_eq!(parse_cache(&text), Some(cached));
    }
}
