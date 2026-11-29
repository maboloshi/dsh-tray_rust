//! `tray.yml` loading: a deliberately small YAML subset.
//!
//! Supported: top-level sections, one nested level, `#` comments, quoted
//! scalars and inline `[a, b]` lists. Anything else is ignored with a warning;
//! a broken config must never stop the tray from starting.

use std::path::{Path, PathBuf};

use crate::i18n::Lang;
use crate::paths;

/// The commented default config, written when "Open tray.yml" runs before a
/// file exists.
pub fn sample_config(lang: Lang) -> &'static str {
    match lang {
        Lang::Zh => include_str!("../assets/tray_Sample_zh.yml"),
        Lang::En => include_str!("../assets/tray_Sample_en.yml"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dsh: Dsh,
    pub restart: Restart,
    pub ui: Ui,
    pub logs: Logs,
    pub update: Update,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dsh {
    /// Explicit path to `@deepseek-ai/dsh/lib/bin.js`; empty means discover.
    pub command: String,
    /// Explicit `node.exe`; empty means the one on `PATH`.
    pub node: String,
    /// Web-capable profile under `$DSH_HOME/profiles`.
    pub profile: String,
    pub port: u16,
    /// `DSH_HOME`; empty means dshvm's active-data or the inherited environment.
    pub home: String,
    pub args: Vec<String>,
    pub auto_start: bool,
    /// Adopt a dsh the tray did not start. Off by default: the tray then treats
    /// the port as taken instead of managing someone else's instance.
    pub allow_external: bool,
    pub start_timeout_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartPolicy {
    Never,
    OnCrash,
    Always,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Restart {
    pub on_exit: RestartPolicy,
    pub window_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DarkMenu {
    Auto,
    Always,
    Never,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ui {
    /// `zh` / `en`; empty follows the Windows UI language.
    pub locale: String,
    pub open_on_start: bool,
    pub mode: String,
    pub dark_menu: DarkMenu,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Logs {
    pub max_bytes: u64,
    pub keep: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateChannel {
    Latest,
    Next,
    Newest,
    Pinned,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub channel: UpdateChannel,
    /// npm registry base URL, `https://` only. See [`DEFAULT_REGISTRY`].
    pub registry: String,
    pub proxy: Proxy,
}

/// How the update check reaches the registry, and what npm is told when an
/// update is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proxy {
    /// Follow the system proxy. The default, and what the tray always did.
    Auto,
    /// Never use a proxy.
    Direct,
    /// An HTTP proxy as `http://host:port`. WinHTTP has no SOCKS support, so
    /// `socks5://` values are rejected while parsing.
    Named(String),
}

/// The official registry; `update.registry` defaults to it.
pub const DEFAULT_REGISTRY: &str = "https://registry.npmjs.org";

impl Default for Settings {
    fn default() -> Self {
        Self {
            dsh: Dsh {
                command: String::new(),
                node: String::new(),
                profile: "web".to_string(),
                port: 3080,
                home: String::new(),
                args: Vec::new(),
                auto_start: true,
                allow_external: false,
                start_timeout_ms: 60_000,
            },
            restart: Restart {
                on_exit: RestartPolicy::OnCrash,
                window_ms: 8_000,
            },
            ui: Ui {
                locale: String::new(),
                open_on_start: true,
                mode: "browser".to_string(),
                dark_menu: DarkMenu::Auto,
            },
            logs: Logs {
                max_bytes: 4 * 1024 * 1024,
                keep: 3,
            },
            update: Update {
                channel: UpdateChannel::Latest,
                registry: DEFAULT_REGISTRY.to_string(),
                proxy: Proxy::Auto,
            },
        }
    }
}

/// Load the config next to the executable or under `%APPDATA%`.
pub fn load() -> (Settings, PathBuf, Vec<String>) {
    let path = paths::config_path();
    match read(&path) {
        Ok((settings, warnings)) => (settings, path, warnings),
        Err(_) => (Settings::default(), path, Vec::new()),
    }
}

/// Read and parse one config file. Unlike [`load`], a read failure is reported:
/// a reload is an explicit request and must not silently fall back to defaults.
pub fn read(path: &Path) -> Result<(Settings, Vec<String>), String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    Ok(parse_str(&text))
}

/// Parse the supported YAML subset. Returns the settings plus human-readable
/// warnings for lines that could not be understood.
pub fn parse_str(text: &str) -> (Settings, Vec<String>) {
    // A BOM written by Notepad would otherwise glue itself to the first key and
    // hide the section header.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut settings = Settings::default();
    let mut warnings = Vec::new();
    let mut section = String::new();

    for (index, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim_end().to_string();
        if line.trim().is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if indent == 0 {
            match trimmed.strip_suffix(':') {
                Some(name) => section = name.trim().to_string(),
                None => warnings.push(format!(
                    "line {}: expected a section, got {trimmed:?}",
                    index + 1
                )),
            }
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            warnings.push(format!("line {}: expected `key: value`", index + 1));
            continue;
        };
        apply(
            &mut settings,
            &section,
            key.trim(),
            value.trim(),
            &mut warnings,
        );
    }
    (settings, warnings)
}

fn apply(
    settings: &mut Settings,
    section: &str,
    key: &str,
    value: &str,
    warnings: &mut Vec<String>,
) {
    match section {
        "dsh" => match key {
            "command" => settings.dsh.command = scalar(value),
            "node" => settings.dsh.node = scalar(value),
            "profile" => {
                let profile = scalar(value);
                if profile.is_empty() {
                    warnings.push("dsh.profile is empty; keeping `web`".to_string());
                } else {
                    settings.dsh.profile = profile;
                }
            }
            "port" => match parse_u64(value) {
                Some(port) if port > 0 && port <= 65_535 => settings.dsh.port = port as u16,
                _ => warnings.push(format!("dsh.port: expected 1..65535, got {value:?}")),
            },
            "home" => settings.dsh.home = scalar(value),
            "args" => settings.dsh.args = list(value),
            "auto_start" => match parse_bool(value) {
                Some(flag) => settings.dsh.auto_start = flag,
                None => warnings.push(format!(
                    "dsh.auto_start: expected true/false, got {value:?}"
                )),
            },
            "allow_external" => match parse_bool(value) {
                Some(flag) => settings.dsh.allow_external = flag,
                None => warnings.push(format!(
                    "dsh.allow_external: expected true/false, got {value:?}"
                )),
            },
            "start_timeout_ms" => match parse_u64(value) {
                Some(ms) if ms >= 1_000 => settings.dsh.start_timeout_ms = ms,
                _ => warnings.push(format!(
                    "dsh.start_timeout_ms: expected >=1000, got {value:?}"
                )),
            },
            _ => warnings.push(format!("unknown key dsh.{key}")),
        },
        "restart" => match key {
            "on_exit" => {
                settings.restart.on_exit = match scalar(value).as_str() {
                    "never" => RestartPolicy::Never,
                    "on_crash" => RestartPolicy::OnCrash,
                    "always" => RestartPolicy::Always,
                    other => {
                        warnings.push(format!("restart.on_exit: unknown value {other:?}"));
                        settings.restart.on_exit
                    }
                };
            }
            "window_ms" => match parse_u64(value) {
                Some(ms) if ms >= 500 => settings.restart.window_ms = ms,
                _ => warnings.push(format!("restart.window_ms: expected >=500, got {value:?}")),
            },
            _ => warnings.push(format!("unknown key restart.{key}")),
        },
        "ui" => match key {
            "locale" => settings.ui.locale = scalar(value),
            "open_on_start" => match parse_bool(value) {
                Some(flag) => settings.ui.open_on_start = flag,
                None => warnings.push(format!(
                    "ui.open_on_start: expected true/false, got {value:?}"
                )),
            },
            "mode" => {
                let mode = scalar(value);
                if mode == "browser" || mode.is_empty() {
                    settings.ui.mode = "browser".to_string();
                } else {
                    warnings.push(format!(
                        "ui.mode: {mode:?} is not implemented yet; the browser UI is used"
                    ));
                    settings.ui.mode = mode;
                }
            }
            "dark_menu" => {
                settings.ui.dark_menu = match scalar(value).as_str() {
                    "always" => DarkMenu::Always,
                    "never" => DarkMenu::Never,
                    "auto" => DarkMenu::Auto,
                    other => {
                        warnings.push(format!("ui.dark_menu: unknown value {other:?}"));
                        settings.ui.dark_menu
                    }
                };
            }
            _ => warnings.push(format!("unknown key ui.{key}")),
        },
        "logs" => match key {
            "max_bytes" => match parse_u64(value) {
                Some(bytes) if bytes >= 64 * 1024 => settings.logs.max_bytes = bytes,
                _ => warnings.push(format!("logs.max_bytes: expected >=65536, got {value:?}")),
            },
            "keep" => match parse_u64(value) {
                Some(keep) if (1..=20).contains(&keep) => settings.logs.keep = keep as u32,
                _ => warnings.push(format!("logs.keep: expected 1..20, got {value:?}")),
            },
            _ => warnings.push(format!("unknown key logs.{key}")),
        },
        "update" => match key {
            "channel" => {
                settings.update.channel = match scalar(value).as_str() {
                    "latest" => UpdateChannel::Latest,
                    "next" => UpdateChannel::Next,
                    "newest" => UpdateChannel::Newest,
                    "pinned" => UpdateChannel::Pinned,
                    other => {
                        warnings.push(format!("update.channel: unknown value {other:?}"));
                        settings.update.channel
                    }
                };
            }
            "registry" => match parse_registry(value) {
                Some(url) => settings.update.registry = url,
                None => warnings.push(format!(
                    "update.registry: expected an https:// base URL, got {value:?}; keeping {}",
                    settings.update.registry
                )),
            },
            "proxy" => match parse_proxy(value) {
                Some(proxy) => settings.update.proxy = proxy,
                None => warnings.push(format!(
                    "update.proxy: expected auto, direct or http://host:port, got {value:?}; \
                     keeping the previous value"
                )),
            },
            _ => warnings.push(format!("unknown key update.{key}")),
        },
        other => warnings.push(format!("unknown section {other:?}")),
    }
}

fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (index, ch) in line.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '#' => return &line[..index],
            None => {}
        }
    }
    line
}

fn scalar(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        let first = bytes[0];
        let last = bytes[value.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

fn list(value: &str) -> Vec<String> {
    let value = value.trim();
    let inner = value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or(value);
    inner
        .split(',')
        .map(|item| scalar(item.trim()))
        .filter(|item| !item.is_empty())
        .collect()
}

fn parse_bool(value: &str) -> Option<bool> {
    match scalar(value).to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

fn parse_u64(value: &str) -> Option<u64> {
    scalar(value).parse::<u64>().ok()
}

/// `update.registry`: an `https://` base URL, stored without a trailing slash.
fn parse_registry(value: &str) -> Option<String> {
    let url = scalar(value);
    let lowered = url.to_ascii_lowercase();
    let rest = lowered.strip_prefix("https://")?.trim_end_matches('/');
    if rest.is_empty() || rest.starts_with('/') || rest.contains(char::is_whitespace) {
        return None;
    }
    // Keep the user's casing; only the scheme is case-insensitive.
    Some(format!(
        "https://{}",
        url["https://".len()..].trim_end_matches('/')
    ))
}

/// `update.proxy`: `auto`, `direct`, or an HTTP proxy written as
/// `http://host:port` / `host:port`. WinHTTP cannot do SOCKS.
fn parse_proxy(value: &str) -> Option<Proxy> {
    let text = scalar(value);
    if text.is_empty() {
        return Some(Proxy::Auto);
    }
    let lowered = text.to_ascii_lowercase();
    match lowered.as_str() {
        "auto" | "system" => return Some(Proxy::Auto),
        "direct" | "none" | "off" => return Some(Proxy::Direct),
        _ => {}
    }
    if lowered.contains("://") && !lowered.starts_with("http://") {
        return None;
    }
    let offset = if lowered.starts_with("http://") {
        "http://".len()
    } else {
        0
    };
    let (host, port) = text[offset..].trim_end_matches('/').rsplit_once(':')?;
    if host.is_empty()
        || host.contains('@')
        || host.contains('/')
        || host.contains(char::is_whitespace)
    {
        return None;
    }
    let port: u16 = port.parse().ok().filter(|port| *port > 0)?;
    Some(Proxy::Named(format!("http://{host}:{port}")))
}

#[cfg(test)]
mod tests {
    use crate::i18n::Lang;

    use super::*;

    #[test]
    fn the_bundled_samples_parse_to_the_defaults() {
        for lang in [Lang::Zh, Lang::En] {
            let (settings, warnings) = parse_str(sample_config(lang));
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(settings, Settings::default());
        }
    }

    #[test]
    fn registry_is_https_and_normalized() {
        let (settings, warnings) =
            parse_str("update:\n  registry: \"https://registry.npmmirror.com/\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.update.registry, "https://registry.npmmirror.com");

        for value in ["http://mirror.example", "ftp://mirror.example", "\"\""] {
            let (settings, warnings) = parse_str(&format!("update:\n  registry: {value}\n"));
            assert_eq!(settings.update.registry, DEFAULT_REGISTRY, "{value}");
            assert_eq!(warnings.len(), 1, "{value}");
        }
    }

    #[test]
    fn proxy_accepts_auto_direct_and_http_authorities() {
        for value in [
            "auto",
            "direct",
            "none",
            "http://127.0.0.1:7890",
            "127.0.0.1:7890",
        ] {
            let (_, warnings) = parse_str(&format!("update:\n  proxy: \"{value}\"\n"));
            assert!(warnings.is_empty(), "{value}: {warnings:?}");
        }

        let (settings, _) = parse_str("update:\n  proxy: \"127.0.0.1:7890\"\n");
        assert_eq!(
            settings.update.proxy,
            Proxy::Named("http://127.0.0.1:7890".to_string())
        );

        for value in [
            "socks5://127.0.0.1:7890",
            "https://127.0.0.1:7890",
            "127.0.0.1",
            ":7890",
        ] {
            let (settings, warnings) = parse_str(&format!("update:\n  proxy: \"{value}\"\n"));
            assert_eq!(settings.update.proxy, Proxy::Auto, "{value}");
            assert_eq!(warnings.len(), 1, "{value}");
        }
    }

    #[test]
    fn defaults_are_web_on_3080() {
        let settings = Settings::default();
        assert_eq!(settings.dsh.profile, "web");
        assert_eq!(settings.dsh.port, 3080);
        assert!(!settings.dsh.allow_external);
        assert_eq!(settings.restart.on_exit, RestartPolicy::OnCrash);
        assert_eq!(settings.update.channel, UpdateChannel::Latest);
    }

    #[test]
    fn parses_the_sample_shape() {
        let text = r#"
dsh:
  profile: web
  port: 3090
  args: ["--foo", "bar"]   # trailing comment
  auto_start: false
  allow_external: true
restart:
  on_exit: always
ui:
  locale: "zh"
  dark_menu: never
logs:
  max_bytes: 1048576
update:
  channel: newest
"#;
        let (settings, warnings) = parse_str(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.dsh.port, 3090);
        assert_eq!(settings.dsh.args, vec!["--foo", "bar"]);
        assert!(!settings.dsh.auto_start);
        assert!(settings.dsh.allow_external);
        assert_eq!(settings.restart.on_exit, RestartPolicy::Always);
        assert_eq!(settings.ui.locale, "zh");
        assert_eq!(settings.ui.dark_menu, DarkMenu::Never);
        assert_eq!(settings.logs.max_bytes, 1_048_576);
        assert_eq!(settings.update.channel, UpdateChannel::Newest);
    }

    #[test]
    fn comments_inside_quotes_survive() {
        let text = "ui:\n  locale: \"a#b\"\n";
        let (settings, warnings) = parse_str(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.ui.locale, "a#b");
    }

    #[test]
    fn a_leading_bom_is_ignored() {
        let text = "\u{feff}dsh:\n  port: 3091\n";
        let (settings, warnings) = parse_str(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.dsh.port, 3091);
    }

    #[test]
    fn browser_mode_is_silent_but_other_modes_warn() {
        let (settings, warnings) = parse_str("ui:\n  mode: browser\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.ui.mode, "browser");

        let (settings, warnings) = parse_str("ui:\n  mode: app_window\n");
        assert_eq!(settings.ui.mode, "app_window");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("ui.mode"), "{warnings:?}");
        assert!(warnings[0].contains("app_window"), "{warnings:?}");

        let (settings, warnings) = parse_str("ui:\n  mode: \"\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.ui.mode, "browser");
    }

    #[test]
    fn bad_values_are_reported_not_fatal() {
        let text = "dsh:\n  port: nope\n  start_timeout_ms: 10\n";
        let (settings, warnings) = parse_str(text);
        assert_eq!(settings.dsh.port, 3080);
        assert_eq!(settings.dsh.start_timeout_ms, 60_000);
        assert_eq!(warnings.len(), 2);
    }
}
