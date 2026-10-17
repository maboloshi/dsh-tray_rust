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
    pub no_token: &'static str,
    pub unknown: &'static str,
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
    state_external: "外部实例",
    state_restarting: "重启中",
    state_failed: "启动失败",
    no_token: "无登录令牌",
    unknown: "-",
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
    state_external: "External",
    state_restarting: "Restarting",
    state_failed: "Failed",
    no_token: "no login token",
    unknown: "-",
    about_text: "DSH Tray\n\nA native Windows tray for hosting the dsh web service.",
};

pub fn t(lang: Lang) -> &'static T {
    match lang {
        Lang::Zh => &ZH,
        Lang::En => &EN,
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
