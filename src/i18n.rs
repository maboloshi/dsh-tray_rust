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
    pub exit_stop: &'static str,
    pub state_stopped: &'static str,
    pub state_starting: &'static str,
    pub state_running: &'static str,
    pub state_external: &'static str,
    pub state_restarting: &'static str,
    pub state_failed: &'static str,
    pub external_readonly: &'static str,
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
    exit_keep: "仅退出托盘（服务继续运行）",
    exit_stop: "退出并停止服务",
    state_stopped: "已停止",
    state_starting: "启动中",
    state_running: "运行中",
    state_external: "外部实例（只读）",
    state_restarting: "重启中",
    state_failed: "启动失败",
    external_readonly: "外部实例：只读，托盘不管理它的启停",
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
    exit_keep: "Exit tray (keep service)",
    exit_stop: "Exit and stop service",
    state_stopped: "Stopped",
    state_starting: "Starting",
    state_running: "Running",
    state_external: "External (read-only)",
    state_restarting: "Restarting",
    state_failed: "Failed",
    external_readonly: "External instance: read-only, the tray does not manage its start/stop",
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
