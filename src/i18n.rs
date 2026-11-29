//! UI strings: Simplified Chinese and English.

use crate::dsh::update::UpdateError;
use crate::settings::Proxy;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

pub struct T {
    pub open_ui: &'static str,
    pub start: &'static str,
    pub stop: &'static str,
    pub restart: &'static str,
    pub log_menu: &'static str,
    pub open_log: &'static str,
    pub open_log_folder: &'static str,
    pub autostart: &'static str,
    pub more_menu: &'static str,
    pub reload_config: &'static str,
    pub reload_failed: &'static str,
    pub reload_done: &'static str,
    pub reload_tray_restart: &'static str,
    pub reload_service_restart: &'static str,
    pub open_config: &'static str,
    pub open_dsh_home: &'static str,
    pub about: &'static str,
    pub exit_menu: &'static str,
    pub exit_keep: &'static str,
    pub exit_keep_hint: &'static str,
    pub exit_stop: &'static str,
    pub exit_plain: &'static str,
    pub exit_detach: &'static str,
    pub hide_unavailable: &'static str,
    pub state_stopped: &'static str,
    pub state_starting: &'static str,
    pub state_running: &'static str,
    pub state_external: &'static str,
    pub state_unmanaged: &'static str,
    pub state_restarting: &'static str,
    pub state_failed: &'static str,
    pub external_readonly: &'static str,
    pub unmanaged_readonly: &'static str,
    pub read_only_error: &'static str,
    pub tray_icon_failed: &'static str,
    pub open_config_failed: &'static str,
    pub no_token: &'static str,
    pub unknown: &'static str,
    pub external_open_hint: &'static str,
    pub conflict_command_line: &'static str,
    pub conflict_fingerprint: &'static str,
    pub conflict_access: &'static str,
    pub conflict_unknown_process: &'static str,
    pub restart_loop: &'static str,
    pub version_menu: &'static str,
    pub no_dshvm: &'static str,
    pub no_versions: &'static str,
    pub check_update: &'static str,
    pub checking_update: &'static str,
    pub up_to_date: &'static str,
    pub pinned_channel: &'static str,
    pub install_update: &'static str,
    pub installing_update: &'static str,
    pub update_available: &'static str,
    pub update_failed: &'static str,
    pub check_failed: &'static str,
    pub update_installed: &'static str,
    pub switch_failed: &'static str,
    pub external_version_hint: &'static str,
    pub about_text: &'static str,
    pub about_version: &'static str,
    pub about_config: &'static str,
    pub about_warnings: &'static str,
    pub about_recent_output: &'static str,
    pub err_spawn_failed: &'static str,
    pub err_start_timeout: &'static str,
    pub err_exited: &'static str,
    pub err_exit_code: &'static str,
    pub err_restart_window: &'static str,
    pub err_port_lost: &'static str,
    pub err_job_create: &'static str,
    pub err_job_config: &'static str,
    pub err_no_free_port: &'static str,
    pub err_bin_missing: &'static str,
    pub err_bin_not_file: &'static str,
    pub err_autostart_open: &'static str,
    pub err_autostart_read: &'static str,
    pub err_autostart_write: &'static str,
    pub err_autostart_delete: &'static str,
    pub err_window_create: &'static str,
}

static ZH: T = T {
    open_ui: "打开 Web UI",
    start: "启动服务",
    stop: "停止服务",
    restart: "重启服务",
    log_menu: "查看日志",
    open_log: "打开日志",
    open_log_folder: "打开日志目录",
    autostart: "开机自启",
    more_menu: "更多",
    reload_config: "重载配置",
    reload_failed: "无法重载 tray.yml",
    reload_done: "配置已重载。",
    reload_tray_restart: "dsh.home / dsh.profile 的改动需要重启托盘才能生效。",
    reload_service_restart: "dsh 启动参数已变化，将在下次启动或重启服务时生效。",
    open_config: "打开 tray.yml",
    open_dsh_home: "打开 DSH 配置目录",
    about: "关于",
    exit_menu: "退出",
    exit_keep: "隐藏托盘（服务继续运行）",
    exit_keep_hint: "隐藏后再次运行 dsh-tray.exe 可恢复图标",
    exit_stop: "退出并停止服务",
    exit_plain: "退出",
    exit_detach: "退出（不停止外部服务）",
    hide_unavailable: "外部实例下没有可隐藏的服务；请用 quit 退出托盘",
    state_stopped: "已停止",
    state_starting: "启动中",
    state_running: "运行中",
    state_external: "外部实例（只读）",
    state_unmanaged: "外部实例（未接管）",
    state_restarting: "重启中",
    state_failed: "启动失败",
    external_readonly: "外部实例：只读，托盘不管理它的启停",
    unmanaged_readonly: "外部 dsh：未接管，只读；「打开 Web UI」仍可用",
    read_only_error: "外部实例只读，不能启停",
    tray_icon_failed: "无法注册托盘图标；将自动重试",
    open_config_failed: "无法打开 tray.yml",
    no_token: "无登录令牌",
    unknown: "-",
    external_open_hint: "这个端口上是外部 dsh 实例，托盘没有它的登录令牌；将打开裸地址，浏览器里仍有有效 cookie 时可直接进入。",
    conflict_command_line: "命令行不是配置的 dsh profile",
    conflict_fingerprint: "HTTP 指纹不是 dsh 的 401 鉴权响应",
    conflict_access: "无法读取该进程的命令行",
    conflict_unknown_process: "未知进程",
    restart_loop: "服务连续崩溃，已暂停自动重启",
    version_menu: "DSH 版本",
    no_dshvm: "未检测到 dshvm",
    no_versions: "没有已安装的版本",
    check_update: "检查更新",
    checking_update: "正在检查更新…",
    up_to_date: "已是最新",
    pinned_channel: "更新已锁定（pinned）",
    install_update: "安装更新",
    installing_update: "正在安装更新…",
    update_available: "发现新版本",
    update_failed: "更新失败",
    check_failed: "检查更新失败",
    update_installed: "更新完成",
    switch_failed: "切换版本失败",
    external_version_hint: "版本已切换；外部实例不会被托盘重启",
    about_text: "DSH 托盘\n\n一个原生 Windows 托盘，用于托管 dsh 的 Web 服务。",
    about_version: "版本",
    about_config: "配置",
    about_warnings: "配置警告：",
    about_recent_output: "最近的输出：",
    err_spawn_failed: "无法启动 dsh（{node}）：{error}\n\n请检查 tray.yml 的 dsh.node / dsh.command",
    err_start_timeout: "启动超时：端口没有就绪",
    err_exited: "服务已退出",
    err_exit_code: "（退出码 {code}）",
    err_restart_window: "重启窗口内没有接替实例",
    err_port_lost: "端口已消失",
    err_job_create: "无法创建 Job Object",
    err_job_config: "无法设置 Job Object",
    err_no_free_port: "从 {port} 开始找不到空闲端口",
    err_bin_missing: "找不到 DeepSeek Harness 的 bin.js：请在 tray.yml 里设置 dsh.command，或安装 dsh / dshvm",
    err_bin_not_file: "dsh bin.js 不存在：{path}",
    err_autostart_open: "打开 Run 注册表失败：{error}",
    err_autostart_read: "读取当前 exe 路径失败：{error}",
    err_autostart_write: "写入开机自启失败：{error}",
    err_autostart_delete: "删除开机自启失败：{error}",
    err_window_create: "无法创建托盘消息窗口",
};

static EN: T = T {
    open_ui: "Open Web UI",
    start: "Start service",
    stop: "Stop service",
    restart: "Restart service",
    log_menu: "Logs",
    open_log: "Open log",
    open_log_folder: "Open log folder",
    autostart: "Start with Windows",
    more_menu: "More",
    reload_config: "Reload config",
    reload_failed: "Cannot reload tray.yml",
    reload_done: "Configuration reloaded.",
    reload_tray_restart: "Changes to dsh.home / dsh.profile need a tray restart.",
    reload_service_restart: "dsh launch settings changed; they apply on the next start or restart.",
    open_config: "Open tray.yml",
    open_dsh_home: "Open DSH home",
    about: "About",
    exit_menu: "Exit",
    exit_keep: "Hide tray (keep service)",
    exit_keep_hint: "Run dsh-tray.exe again to bring the icon back",
    exit_stop: "Exit and stop service",
    exit_plain: "Exit",
    exit_detach: "Exit (leave external service running)",
    hide_unavailable: "nothing to hide for an external instance; use quit to exit the tray",
    state_stopped: "Stopped",
    state_starting: "Starting",
    state_running: "Running",
    state_external: "External (read-only)",
    state_unmanaged: "External (unmanaged)",
    state_restarting: "Restarting",
    state_failed: "Failed",
    external_readonly: "External instance: read-only, the tray does not manage its start/stop",
    unmanaged_readonly: "External dsh: unmanaged, read-only; Open Web UI still works",
    read_only_error: "external instance is read-only",
    tray_icon_failed: "Cannot register the tray icon; will retry",
    open_config_failed: "Cannot open tray.yml",
    no_token: "no login token",
    unknown: "-",
    external_open_hint: "This port is an external dsh instance and the tray has no login token. The plain URL will open; it works only while the browser still has a valid cookie.",
    conflict_command_line: "its command line is not the configured dsh profile",
    conflict_fingerprint: "its HTTP response is not dsh's 401 authentication challenge",
    conflict_access: "its command line could not be read",
    conflict_unknown_process: "unknown process",
    restart_loop: "The service crashed repeatedly; automatic restart is paused",
    version_menu: "DSH version",
    no_dshvm: "dshvm not found",
    no_versions: "No installed versions",
    check_update: "Check for updates",
    checking_update: "Checking for updates…",
    up_to_date: "Up to date",
    pinned_channel: "Updates pinned",
    install_update: "Install update",
    installing_update: "Installing update…",
    update_available: "New version available",
    update_failed: "Update failed",
    check_failed: "Update check failed",
    update_installed: "Update installed",
    switch_failed: "Version switch failed",
    external_version_hint: "Version switched; an external instance is left running",
    about_text: "DSH Tray\n\nA native Windows tray for hosting the dsh web service.",
    about_version: "Version",
    about_config: "Config",
    about_warnings: "Configuration warnings:",
    about_recent_output: "Recent output:",
    err_spawn_failed: "Cannot start dsh ({node}): {error}\n\ncheck dsh.node / dsh.command in tray.yml",
    err_start_timeout: "Start timed out: the port never became ready",
    err_exited: "Service exited",
    err_exit_code: " (exit code {code})",
    err_restart_window: "No replacement appeared in the restart window",
    err_port_lost: "the port disappeared",
    err_job_create: "Cannot create the Job Object",
    err_job_config: "Cannot configure the Job Object",
    err_no_free_port: "No free port starting at {port}",
    err_bin_missing: "DeepSeek Harness bin.js not found: set dsh.command in tray.yml, or install dsh / dshvm",
    err_bin_not_file: "dsh bin.js does not exist: {path}",
    err_autostart_open: "Cannot open the Run registry key: {error}",
    err_autostart_read: "Cannot read the current executable path: {error}",
    err_autostart_write: "Cannot write the auto-start entry: {error}",
    err_autostart_delete: "Cannot delete the auto-start entry: {error}",
    err_window_create: "Cannot create the tray message window",
};

pub fn t(lang: Lang) -> &'static T {
    match lang {
        Lang::Zh => &ZH,
        Lang::En => &EN,
    }
}

/// How the configured proxy is described in dialogs.
pub fn proxy_label(lang: Lang, proxy: &Proxy) -> String {
    match (lang, proxy) {
        (Lang::Zh, Proxy::Auto) => "auto（跟随系统代理）".to_string(),
        (Lang::Zh, Proxy::Direct) => "direct（直连）".to_string(),
        (Lang::Zh, Proxy::Named(url)) => format!("自定义（{url}）"),
        (Lang::En, Proxy::Auto) => "auto (system proxy)".to_string(),
        (Lang::En, Proxy::Direct) => "direct (no proxy)".to_string(),
        (Lang::En, Proxy::Named(url)) => format!("custom ({url})"),
    }
}

/// A named cause for the `ERROR_WINHTTP_*` codes worth explaining. Unknown
/// codes stay unnamed instead of guessing.
fn winhttp_cause(lang: Lang, code: u32) -> Option<&'static str> {
    let zh = matches!(lang, Lang::Zh);
    match code {
        12_007 => Some(if zh {
            "域名解析失败"
        } else {
            "the name could not be resolved"
        }),
        12_002 => Some(if zh {
            "连接超时，可能被防火墙或代理拦截"
        } else {
            "the connection timed out"
        }),
        12_029 => Some(if zh {
            "连接被拒绝或网络不可达；常见原因是 IPv6 不通，或代理没生效"
        } else {
            "connection refused or unreachable; a broken IPv6 route or a proxy that is not running looks like this"
        }),
        12_157 => Some(if zh {
            "TLS 安全通道失败"
        } else {
            "the TLS secure channel failed"
        }),
        12_175 => Some(if zh {
            "TLS 证书校验失败"
        } else {
            "TLS certificate validation failed"
        }),
        _ => None,
    }
}

fn staged(lang: Lang, code: u32, prefix_zh: &str, prefix_en: &str) -> String {
    let cause = winhttp_cause(lang, code);
    match (lang, cause) {
        (Lang::Zh, Some(cause)) => format!("{prefix_zh}（错误 {code}：{cause}）。"),
        (Lang::Zh, None) => format!("{prefix_zh}（错误 {code}）。"),
        (Lang::En, Some(cause)) => format!("{prefix_en} (error {code}: {cause})."),
        (Lang::En, None) => format!("{prefix_en} (error {code})."),
    }
}

/// The body of the "update check failed" dialog: what failed, which source and
/// proxy were in use, and where to change them.
pub fn update_failure(lang: Lang, error: &UpdateError, registry: &str, proxy: &str) -> String {
    let zh = matches!(lang, Lang::Zh);
    let detail = match error {
        UpdateError::InvalidRegistry(url) => {
            if zh {
                format!(
                    "更新源地址无效：{url}\n\
                     update.registry 只接受 https:// 地址，例如 https://registry.npmjs.org。"
                )
            } else {
                format!(
                    "Invalid update source: {url}\n\
                     update.registry accepts https:// URLs only, for example https://registry.npmjs.org."
                )
            }
        }
        UpdateError::Session(code) => staged(
            lang,
            *code,
            "无法初始化 WinHTTP 会话",
            "Could not start the WinHTTP session",
        ),
        UpdateError::Connect(code) => staged(
            lang,
            *code,
            &format!("无法连接更新源 {registry}"),
            &format!("Could not connect to the update source {registry}"),
        ),
        UpdateError::Request(code) => staged(
            lang,
            *code,
            "无法创建 HTTP 请求",
            "Could not create the HTTP request",
        ),
        UpdateError::Send(code) => staged(
            lang,
            *code,
            "无法发送请求",
            "Could not send the request",
        ),
        UpdateError::Receive(code) => staged(
            lang,
            *code,
            "已连接但没收到响应",
            "Connected, but no response arrived",
        ),
        UpdateError::Status(code) => {
            if zh {
                format!("更新源返回 HTTP {code}。")
            } else {
                format!("The update source answered HTTP {code}.")
            }
        }
        UpdateError::Body => (if zh {
            "更新源返回的数据无法解析。"
        } else {
            "The update source returned data that could not be parsed."
        })
        .to_string(),
        UpdateError::Tags => (if zh {
            "更新源没有返回 dist-tags；该源可能不支持 /-/package/<包名>/dist-tags 端点。"
        } else {
            "The update source returned no dist-tags; it may not support the /-/package/<name>/dist-tags endpoint."
        })
        .to_string(),
    };
    let footer = if zh {
        format!(
            "当前源：{registry}\n\
             代理策略：{proxy}\n\
             可在 tray.yml 里改 update.registry（如 https://registry.npmmirror.com）\
             或 update.proxy（如 http://127.0.0.1:7890），改完重启托盘。"
        )
    } else {
        format!(
            "Source: {registry}\n\
             Proxy: {proxy}\n\
             Change update.registry (e.g. https://registry.npmmirror.com) or update.proxy \
             (e.g. http://127.0.0.1:7890) in tray.yml, then restart the tray."
        )
    };
    format!("{detail}\n{footer}")
}

/// A port the tray cannot use: a one-line `summary` for the status line and
/// tooltip, plus the full `hint` for dialogs and wrapped menu rows.
pub struct Blocked {
    pub summary: String,
    pub hint: String,
}

/// A localized explanation for a port that belongs to something else.
pub fn port_conflict(lang: Lang, port: u16, pid: u32, name: &str, reason: &str) -> Blocked {
    match lang {
        Lang::Zh => Blocked {
            summary: "端口被其他程序占用".to_string(),
            hint: format!(
                "端口 {port} 被 {name}（PID {pid}）占用：{reason}；停止它，或改用别的端口。"
            ),
        },
        Lang::En => Blocked {
            summary: "Port used by another program".to_string(),
            hint: format!(
                "Port {port} is held by {name} (PID {pid}): {reason}; stop it or pick another port."
            ),
        },
    }
}

/// A localized explanation for a dsh on the port that the tray leaves
/// unmanaged because `dsh.allow_external` is off.
pub fn external_not_adopted(lang: Lang, port: u16, pid: u32) -> Blocked {
    match lang {
        Lang::Zh => Blocked {
            summary: "外部 dsh 未接管".to_string(),
            hint: format!(
                "端口 {port} 上是外部 dsh（PID {pid}）；「打开 Web UI」仍可用；要托管请停止它，或开启 dsh.allow_external。"
            ),
        },
        Lang::En => Blocked {
            summary: "External dsh not managed".to_string(),
            hint: format!(
                "Port {port} is held by an external dsh (PID {pid}); Open Web UI still works; stop it or enable dsh.allow_external to manage it."
            ),
        },
    }
}

/// Config override first, then the Windows UI language.
pub fn detect(config_locale: &str) -> Lang {
    let configured = config_locale.trim().to_ascii_lowercase();
    if configured.starts_with("zh") {
        return Lang::Zh;
    }
    if configured.starts_with("en") {
        return Lang::En;
    }
    if system_is_chinese() {
        Lang::Zh
    } else {
        Lang::En
    }
}

fn system_is_chinese() -> bool {
    // Primary language id 0x04 is Chinese (any script/region).
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    id & 0x3ff == 0x04
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_failures_name_the_source_the_code_and_a_cause() {
        let proxy = proxy_label(Lang::Zh, &Proxy::Auto);
        let text = update_failure(
            Lang::Zh,
            &UpdateError::Connect(12_029),
            "https://registry.npmjs.org",
            &proxy,
        );
        assert!(text.contains("registry.npmjs.org"), "{text}");
        assert!(text.contains("12029"), "{text}");
        assert!(text.contains("IPv6"), "{text}");
        assert!(text.contains("update.registry"), "{text}");

        let proxy = proxy_label(Lang::En, &Proxy::Named("http://127.0.0.1:7890".into()));
        let text = update_failure(
            Lang::En,
            &UpdateError::Status(404),
            "https://mirror.test",
            &proxy,
        );
        assert!(text.contains("HTTP 404"), "{text}");
        assert!(text.contains("127.0.0.1:7890"), "{text}");
    }

    #[test]
    fn invalid_registries_point_at_the_https_requirement() {
        let text = update_failure(
            Lang::En,
            &UpdateError::InvalidRegistry("http://mirror.test".into()),
            "http://mirror.test",
            "auto (system proxy)",
        );
        assert!(text.contains("https://"), "{text}");
    }
}
