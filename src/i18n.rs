//! UI strings: Simplified Chinese and English.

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
