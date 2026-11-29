//! npm dist-tag checks and dshvm installs.
//!
//! Tags are cached for 24 hours under `%LOCALAPPDATA%\dsh-tray\update.json`,
//! keyed by the registry they came from. Installs run `dshvm install` then
//! `dshvm use` through its Node entrypoint, forwarding the registry and the
//! configured proxy to the npm invocations inside.

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NAMED_PROXY,
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};

use crate::dsh::semver;
use crate::dsh::versions::Dshvm;
use crate::settings::{Proxy, UpdateChannel};

pub const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// The npm dist-tag listing, the same endpoint `npm dist-tag ls` uses.
const DIST_TAGS_PATH: &str = "/-/package/@deepseek-ai/dsh/dist-tags";
const HTTP_TIMEOUT_MS: i32 = 8_000;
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
    /// The registry these tags came from; a cache from another source is stale.
    pub registry: String,
    pub tags: TagInfo,
}

/// A failure of the update check, split by the step that failed so the dialog
/// can name a cause instead of printing one generic sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// `update.registry` is not an `https://` base URL.
    InvalidRegistry(String),
    /// `WinHttpOpen` failed.
    Session(u32),
    /// `WinHttpConnect` failed (DNS, unreachable host, blocked port).
    Connect(u32),
    /// `WinHttpOpenRequest` failed.
    Request(u32),
    /// `WinHttpSendRequest` failed (TLS handshake, proxy, timeout).
    Send(u32),
    /// `WinHttpReceiveResponse` failed.
    Receive(u32),
    /// The registry answered with something other than 200.
    Status(u32),
    /// The answer was not the JSON dist-tag object we expect.
    Body,
    /// The answer was JSON but carried no dist-tags.
    Tags,
}

/// A registry base URL split into the pieces WinHTTP needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    /// Normalized base URL without a trailing slash; this is the cache key.
    pub url: String,
    pub host: String,
    pub port: u16,
    /// Optional path prefix, empty or starting with `/`.
    pub base_path: String,
}

impl Registry {
    /// Only `https://` is accepted: the update check decides what gets
    /// downloaded and installed, so it must not run over plaintext.
    pub fn parse(value: &str) -> Result<Self, UpdateError> {
        let url = value.trim();
        let invalid = || UpdateError::InvalidRegistry(url.to_string());
        let lowered = url.to_ascii_lowercase();
        let Some(after_scheme) = lowered.strip_prefix("https://") else {
            return Err(invalid());
        };
        let offset = url.len() - after_scheme.len();
        let rest = url[offset..].trim_end_matches('/');
        let (authority, base_path) = match rest.find('/') {
            Some(index) => (&rest[..index], rest[index..].to_string()),
            None => (rest, String::new()),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => {
                let port: u16 = port.parse().map_err(|_| invalid())?;
                (host, port)
            }
            None => (authority, 443),
        };
        if host.is_empty() || host.contains(char::is_whitespace) || host.contains('@') {
            return Err(invalid());
        }
        Ok(Self {
            url: format!("https://{authority}{base_path}"),
            host: host.to_string(),
            port,
            base_path,
        })
    }

    fn request_path(&self) -> String {
        format!("{}{DIST_TAGS_PATH}", self.base_path)
    }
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

/// A cache entry, but only when it was written for this registry.
pub fn load_cache(registry: &str) -> Option<CachedTags> {
    let text = std::fs::read_to_string(cache_path()).ok()?;
    parse_cache(&text, registry)
}

pub fn is_fresh(cached: &CachedTags) -> bool {
    now_secs().saturating_sub(cached.checked_at) < CACHE_TTL.as_secs()
}

/// Fetch tags from the registry and persist the cache. Errors never include
/// the cache.
pub fn check(registry: &str, proxy: &Proxy) -> Result<CachedTags, UpdateError> {
    let registry = Registry::parse(registry)?;
    let tags = fetch_tags(&registry, proxy)?;
    let cached = CachedTags {
        checked_at: now_secs(),
        registry: registry.url,
        tags,
    };
    let _ = save_cache(&cached);
    Ok(cached)
}

pub fn save_cache(cached: &CachedTags) -> Result<(), String> {
    let value = json!({
        "checked_at": cached.checked_at,
        "registry": cached.registry,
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

pub fn parse_cache(text: &str, registry: &str) -> Option<CachedTags> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("registry")?.as_str()? != registry {
        return None;
    }
    let checked_at = value.get("checked_at")?.as_u64()?;
    let tags = parse_tags(value.get("tags")?)?;
    Some(CachedTags {
        checked_at,
        registry: registry.to_string(),
        tags,
    })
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
pub fn install_and_switch(
    dshvm: &Dshvm,
    version: &str,
    registry: &str,
    proxy: &Proxy,
    log_path: &Path,
) -> Result<(), String> {
    run_logged(
        dshvm,
        &["install", version],
        registry,
        proxy,
        log_path,
        INSTALL_TIMEOUT,
    )?;
    run_logged(
        dshvm,
        &["use", version],
        registry,
        proxy,
        log_path,
        USE_TIMEOUT,
    )?;
    Ok(())
}

/// dshvm resolves and downloads through the `npm` CLI, which reads
/// `npm_config_*` from the environment, so the same registry and proxy the
/// check used also apply to the install.
fn apply_environment(command: &mut std::process::Command, registry: &str, proxy: &Proxy) {
    command.env("npm_config_registry", registry);
    if let Proxy::Named(text) = proxy {
        command.env("npm_config_proxy", text);
        command.env("npm_config_https_proxy", text);
    }
}

fn run_logged(
    dshvm: &Dshvm,
    arguments: &[&str],
    registry: &str,
    proxy: &Proxy,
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
    apply_environment(&mut command, registry, proxy);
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

fn fetch_tags(registry: &Registry, proxy: &Proxy) -> Result<TagInfo, UpdateError> {
    unsafe {
        let proxy_text = match proxy {
            Proxy::Named(text) => Some(wide(text)),
            Proxy::Auto | Proxy::Direct => None,
        };
        let access = match proxy {
            Proxy::Auto => WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            Proxy::Direct => WINHTTP_ACCESS_TYPE_NO_PROXY,
            Proxy::Named(_) => WINHTTP_ACCESS_TYPE_NAMED_PROXY,
        };
        let Some(session) = Handle::new(WinHttpOpen(
            wide("dsh-tray/0.1").as_ptr(),
            access,
            proxy_text
                .as_ref()
                .map_or(ptr::null(), |text| text.as_ptr()),
            ptr::null(),
            0,
        )) else {
            return Err(UpdateError::Session(last_error()));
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
            wide(&registry.host).as_ptr(),
            registry.port,
            0,
        )) else {
            return Err(UpdateError::Connect(last_error()));
        };
        let path = registry.request_path();
        let Some(request) = Handle::new(WinHttpOpenRequest(
            connect.raw(),
            wide("GET").as_ptr(),
            wide(&path).as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )) else {
            return Err(UpdateError::Request(last_error()));
        };
        if WinHttpSendRequest(request.raw(), ptr::null(), 0, ptr::null(), 0, 0, 0) == 0 {
            return Err(UpdateError::Send(last_error()));
        }
        if WinHttpReceiveResponse(request.raw(), ptr::null_mut()) == 0 {
            return Err(UpdateError::Receive(last_error()));
        }
        match query_status(request.raw()) {
            Some(200) => {}
            Some(status) => return Err(UpdateError::Status(status)),
            None => return Err(UpdateError::Receive(last_error())),
        }
        let body = read_body(request.raw());
        let value: Value = serde_json::from_slice(&body).map_err(|_| UpdateError::Body)?;
        parse_tags(&value).ok_or(UpdateError::Tags)
    }
}

fn last_error() -> u32 {
    unsafe { GetLastError() }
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
    fn cache_round_trips_and_belongs_to_its_registry() {
        let cached = CachedTags {
            checked_at: 1234,
            registry: "https://registry.npmjs.org".to_string(),
            tags: tags(),
        };
        let text = serde_json::to_string(&json!({
            "checked_at": cached.checked_at,
            "registry": cached.registry,
            "tags": {
                "latest": cached.tags.latest,
                "next": cached.tags.next,
                "alpha": cached.tags.alpha,
            }
        }))
        .expect("json");
        assert_eq!(
            parse_cache(&text, "https://registry.npmjs.org"),
            Some(cached.clone())
        );
        assert_eq!(parse_cache(&text, "https://registry.npmmirror.com"), None);
    }

    #[test]
    fn registries_are_https_and_split_into_host_port_and_path() {
        let official = Registry::parse("https://registry.npmjs.org").expect("official");
        assert_eq!(official.host, "registry.npmjs.org");
        assert_eq!(official.port, 443);
        assert_eq!(official.base_path, "");
        assert_eq!(official.url, "https://registry.npmjs.org");
        assert_eq!(
            official.request_path(),
            "/-/package/@deepseek-ai/dsh/dist-tags"
        );

        let mirror = Registry::parse("https://registry.npmmirror.com/").expect("mirror");
        assert_eq!(mirror.url, "https://registry.npmmirror.com");

        let ported = Registry::parse("https://npm.corp.example:8443/npm/").expect("ported");
        assert_eq!(ported.host, "npm.corp.example");
        assert_eq!(ported.port, 8443);
        assert_eq!(ported.base_path, "/npm");
        assert_eq!(
            ported.request_path(),
            "/npm/-/package/@deepseek-ai/dsh/dist-tags"
        );

        for bad in [
            "http://registry.npmjs.org",
            "ftp://registry.npmjs.org",
            "https://",
            "https:///npm",
            "https://registry.npmjs.org:notaport",
            "",
        ] {
            assert_eq!(
                Registry::parse(bad),
                Err(UpdateError::InvalidRegistry(bad.to_string())),
                "{bad}"
            );
        }
    }

    #[test]
    fn named_proxies_reach_npm_and_winhttp_verbatim() {
        let mut command = std::process::Command::new("cmd");
        apply_environment(
            &mut command,
            "https://registry.npmmirror.com",
            &Proxy::Named("http://127.0.0.1:7890".to_string()),
        );
        let env: Vec<_> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().to_string(),
                    value.map(|value| value.to_string_lossy().to_string()),
                )
            })
            .collect();
        assert!(env.contains(&(
            "npm_config_registry".to_string(),
            Some("https://registry.npmmirror.com".to_string())
        )));
        assert!(env.contains(&(
            "npm_config_proxy".to_string(),
            Some("http://127.0.0.1:7890".to_string())
        )));
        assert!(env.contains(&(
            "npm_config_https_proxy".to_string(),
            Some("http://127.0.0.1:7890".to_string())
        )));
    }

    #[test]
    fn auto_and_direct_leave_npm_proxy_settings_alone() {
        for proxy in [Proxy::Auto, Proxy::Direct] {
            let mut command = std::process::Command::new("cmd");
            apply_environment(&mut command, "https://registry.npmjs.org", &proxy);
            assert!(
                command
                    .get_envs()
                    .all(|(key, _)| key.to_string_lossy() != "npm_config_proxy")
            );
        }
    }
}
