//! The tray application: state, menu actions and icon refreshes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetSystemMetrics, SM_CXSMICON, SetTimer,
};

use crate::dsh::discover::{self, Endpoint, OtherInstance, OtherReason};
use crate::dsh::server::{self, Server};
use crate::dsh::token;
use crate::i18n::{self, Lang};
use crate::icon::{self, IconState};
use crate::paths;
use crate::settings::Settings;
use crate::state::ServerState;
use crate::win;
use crate::win::menu::{self, Action};

const TIMER_ID: usize = 1;
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(3);

pub struct App {
    pub hwnd: HWND,
    pub settings: Settings,
    pub lang: Lang,
    pub config_path: PathBuf,
    pub warnings: Vec<String>,
    pub server: Server,
    pub icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
    icon_state: Option<(IconState, bool)>,
    pub autostart: bool,
    pending_open: bool,
    last_discovery: Instant,
    port_blocked: bool,
    external_pid: Option<u32>,
    rapid_restarts: u32,
    rapid_restart_since: Option<Instant>,
}

/// Mutex name scoped to "this DSH home + this profile".
pub fn instance_name(settings: &Settings) -> String {
    let home = match settings.dsh.home.trim() {
        "" => paths::dsh_home().display().to_string(),
        home => paths::expand(home),
    };
    let mut hasher = DefaultHasher::new();
    home.hash(&mut hasher);
    settings.dsh.profile.hash(&mut hasher);
    format!("Local\\dsh-tray-{:016x}", hasher.finish())
}

pub fn run(
    settings: Settings,
    config_path: PathBuf,
    warnings: Vec<String>,
    lang: Lang,
) -> Result<(), String> {
    let mut app = Box::new(App::new(settings, config_path, warnings, lang));
    let pointer = app.as_mut() as *mut App;
    let hwnd = win::create_message_window(pointer)?;
    app.hwnd = hwnd;
    app.init()?;
    win::run_message_loop();
    drop(app);
    Ok(())
}

impl App {
    fn new(settings: Settings, config_path: PathBuf, warnings: Vec<String>, lang: Lang) -> Self {
        let server = Server::stopped(&settings);
        Self {
            hwnd: std::ptr::null_mut(),
            settings,
            lang,
            config_path,
            warnings,
            server,
            icon: std::ptr::null_mut(),
            icon_state: None,
            autostart: false,
            pending_open: false,
            last_discovery: Instant::now(),
            port_blocked: false,
            external_pid: None,
            rapid_restarts: 0,
            rapid_restart_since: None,
        }
    }

    fn init(&mut self) -> Result<(), String> {
        self.autostart = win::autostart::is_enabled();
        self.refresh_icon(true);
        if !win::add_icon(self.hwnd, self.icon, &self.tooltip()) {
            return Err("无法注册托盘图标".to_string());
        }
        unsafe {
            SetTimer(self.hwnd, TIMER_ID, 1000, None);
        }
        self.apply_theme();
        self.server.poll();
        self.refresh_icon(false);
        self.discover_external(false);

        if self.settings.dsh.auto_start && self.server.state() == ServerState::Stopped {
            self.start_with_notice(false);
        }
        if self.settings.ui.open_on_start && self.server.state() == ServerState::Running {
            self.open_now();
        }
        Ok(())
    }

    pub fn tick(&mut self) {
        let before = self.server.state();
        self.server.poll();
        let after = self.server.state();
        if before != after {
            self.refresh_icon(false);
        }
        if self.pending_open && matches!(after, ServerState::Running | ServerState::External) {
            self.pending_open = false;
            self.open_now();
        }
        if self.server.take_restart_request() {
            self.restart_after_crash();
        }
        if self.server.state() == ServerState::Running && self.server.uptime_secs() >= 60 {
            self.rapid_restarts = 0;
            self.rapid_restart_since = None;
        }
        self.maybe_discover();
    }

    pub fn open_ui(&mut self) {
        match self.server.state() {
            ServerState::Running => self.open_now(),
            ServerState::External => {
                win::warning(i18n::t(self.lang).external_open_hint);
                self.open_now();
            }
            ServerState::Stopped | ServerState::Failed => {
                self.pending_open = true;
                self.start();
            }
            _ => self.pending_open = true,
        }
    }

    pub fn start(&mut self) {
        self.start_with_notice(true);
    }

    fn start_with_notice(&mut self, notify: bool) {
        if self.server.state().is_active() {
            return;
        }
        self.rapid_restarts = 0;
        self.rapid_restart_since = None;
        // An occupied port is never assumed to be dsh: fingerprint it first.
        if server::port_open(self.settings.dsh.port) {
            match discover::inspect(&self.settings, self.settings.dsh.port) {
                Endpoint::Free => {}
                Endpoint::Dsh(instance) => {
                    self.port_blocked = false;
                    self.external_pid = Some(instance.pid);
                    let cached = token::load_for(&instance);
                    self.server.mark_external(&instance, cached);
                    self.refresh_icon(true);
                    return;
                }
                Endpoint::Other(other) => {
                    self.report_conflict(&other, notify);
                    return;
                }
            }
        }
        match Server::start(&self.settings) {
            Ok(server) => {
                self.port_blocked = false;
                self.external_pid = None;
                self.server = server;
                self.refresh_icon(true);
            }
            Err(error) => {
                self.port_blocked = false;
                win::fatal(&error);
            }
        }
    }

    fn restart_after_crash(&mut self) {
        let now = Instant::now();
        if self
            .rapid_restart_since
            .is_none_or(|since| now.duration_since(since) > Duration::from_secs(60))
        {
            self.rapid_restart_since = Some(now);
            self.rapid_restarts = 0;
        }
        self.rapid_restarts = self.rapid_restarts.saturating_add(1);
        if self.rapid_restarts > 3 {
            self.server
                .mark_failed(i18n::t(self.lang).restart_loop.to_string());
            self.refresh_icon(true);
            return;
        }

        let preferred = self.server.port();
        if server::port_open(preferred) {
            let replaced = discover::inspect_profile(self.server.profile(), preferred);
            if let Endpoint::Dsh(instance) = replaced {
                let cached = token::load_for(&instance);
                self.server.mark_external(&instance, cached);
                self.refresh_icon(true);
                return;
            }
        }

        match Server::start_at(&self.settings, preferred) {
            Ok(server) => {
                self.port_blocked = false;
                self.external_pid = None;
                self.server = server;
                self.refresh_icon(true);
            }
            Err(error) => {
                self.server.mark_failed(error);
                self.refresh_icon(true);
            }
        }
    }

    /// Poll discovery only when no child is owned. A conflict is remembered
    /// until the port frees up, so a hostile listener cannot stall the UI with
    /// repeated HTTP probes.
    fn maybe_discover(&mut self) {
        if self.server.state().is_owned() {
            return;
        }
        if self.last_discovery.elapsed() < DISCOVERY_INTERVAL {
            return;
        }
        self.last_discovery = Instant::now();
        let port = self.settings.dsh.port;
        let state = self.server.state();

        if !server::port_open(port) {
            let was_blocked = self.port_blocked;
            self.port_blocked = false;
            self.external_pid = None;
            if state == ServerState::External || (state == ServerState::Failed && was_blocked) {
                self.server.mark_stopped();
                self.refresh_icon(true);
            }
            return;
        }

        match state {
            ServerState::Stopped => self.discover_external(false),
            ServerState::External if discover::listener_pid(port) != self.external_pid => {
                self.discover_external(false);
            }
            _ => {}
        }
    }

    fn discover_external(&mut self, notify: bool) {
        if self.server.state().is_owned() {
            return;
        }
        let port = self.settings.dsh.port;
        if !server::port_open(port) {
            let was_blocked = self.port_blocked;
            self.port_blocked = false;
            self.external_pid = None;
            if self.server.state() == ServerState::External
                || (self.server.state() == ServerState::Failed && was_blocked)
            {
                self.server.mark_stopped();
                self.refresh_icon(true);
            }
            return;
        }

        match discover::inspect(&self.settings, port) {
            Endpoint::Free => {
                let was_blocked = self.port_blocked;
                self.port_blocked = false;
                self.external_pid = None;
                if self.server.state() == ServerState::External
                    || (self.server.state() == ServerState::Failed && was_blocked)
                {
                    self.server.mark_stopped();
                    self.refresh_icon(true);
                }
            }
            Endpoint::Dsh(instance) => {
                self.port_blocked = false;
                self.external_pid = Some(instance.pid);
                if self.server.state() != ServerState::External
                    || self.server.port() != instance.port
                {
                    let cached = token::load_for(&instance);
                    self.server.mark_external(&instance, cached);
                    self.refresh_icon(true);
                }
            }
            Endpoint::Other(other) => {
                if !self.port_blocked || self.server.state() != ServerState::Failed {
                    self.report_conflict(&other, notify);
                }
            }
        }
    }

    fn report_conflict(&mut self, other: &OtherInstance, notify: bool) {
        let strings = i18n::t(self.lang);
        let name = other
            .name
            .as_deref()
            .unwrap_or(strings.conflict_unknown_process);
        let reason = match other.reason {
            OtherReason::CommandLine => strings.conflict_command_line,
            OtherReason::Fingerprint => strings.conflict_fingerprint,
            OtherReason::AccessDenied => strings.conflict_access,
        };
        let message = i18n::port_conflict(self.lang, other.port, other.pid, name, reason);
        self.port_blocked = true;
        self.external_pid = None;
        self.server.mark_failed(message.clone());
        self.refresh_icon(true);
        if notify {
            win::warning(&message);
        }
    }

    pub fn stop(&mut self) {
        if self.server.state().is_owned() {
            self.server.stop();
            self.port_blocked = false;
            self.external_pid = None;
            self.refresh_icon(true);
        }
    }

    pub fn restart(&mut self) {
        if !self.server.state().is_owned() {
            return;
        }
        self.rapid_restarts = 0;
        self.rapid_restart_since = None;
        self.server.stop();
        self.start_with_notice(true);
    }

    pub fn dispatch(&mut self, action: Action) {
        match action {
            Action::Open => self.open_ui(),
            Action::Start => self.start(),
            Action::Stop => self.stop(),
            Action::Restart => self.restart(),
            Action::OpenLog => self.open_log(),
            Action::OpenLogFolder => self.open_log_folder(),
            Action::ToggleAutostart => self.toggle_autostart(),
            Action::OpenConfig => self.open_config(),
            Action::OpenDshHome => self.open_dsh_home(),
            Action::About => self.about(),
            Action::QuitKeep => self.quit(true),
            Action::QuitStop => self.quit(false),
        }
    }

    pub fn show_menu(&mut self, x: i32, y: i32) {
        menu::show(self, x, y);
    }

    pub fn re_add_icon(&mut self) {
        if !self.icon.is_null() {
            win::add_icon(self.hwnd, self.icon, &self.tooltip());
        }
    }

    pub fn apply_theme(&mut self) {
        win::apply_dark_mode(self.hwnd, self.settings.ui.dark_menu);
    }

    fn open_now(&mut self) {
        win::shell::open(&self.server.url());
    }

    fn toggle_autostart(&mut self) {
        let next = !self.autostart;
        match win::autostart::set(next) {
            Ok(()) => self.autostart = next,
            Err(error) => win::fatal(&error),
        }
    }

    fn open_log(&mut self) {
        let path = self.server.log_path().to_path_buf();
        if path.exists() {
            win::shell::open(&path.display().to_string());
        } else {
            self.open_log_folder();
        }
    }

    fn open_log_folder(&mut self) {
        win::shell::open(&paths::log_dir().display().to_string());
    }

    fn open_config(&mut self) {
        if self.config_path.exists() {
            win::shell::open(&self.config_path.display().to_string());
        } else {
            let parent = self
                .config_path
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(paths::appdata_dir);
            win::shell::open(&parent.display().to_string());
        }
    }

    fn open_dsh_home(&mut self) {
        let home = match self.settings.dsh.home.trim() {
            "" => paths::dsh_home(),
            home => PathBuf::from(paths::expand(home)),
        };
        win::shell::open(&home.display().to_string());
    }

    fn about(&mut self) {
        let mut text = format!(
            "{}\n\n版本 {}\n配置 {}",
            i18n::t(self.lang).about_text,
            env!("CARGO_PKG_VERSION"),
            self.config_path.display()
        );
        if !self.warnings.is_empty() {
            text.push_str("\n\n配置警告：");
            for warning in &self.warnings {
                text.push_str("\n· ");
                text.push_str(warning);
            }
        }
        if self.server.state() == ServerState::Failed {
            let lines = self.server.last_lines();
            if !lines.is_empty() {
                text.push_str("\n\n最近的输出：");
                for line in lines.iter().rev().take(8).rev() {
                    text.push('\n');
                    text.push_str(line);
                }
            }
        }
        win::about(self.hwnd, &text);
    }

    fn quit(&mut self, keep_server: bool) {
        if keep_server {
            self.server.detach();
        } else {
            self.server.stop();
        }
        unsafe { DestroyWindow(self.hwnd) };
    }

    pub fn status_line(&self) -> String {
        let label = self.state_label();
        let version = self.server.version().unwrap_or(i18n::t(self.lang).unknown);
        let mut line = format!(
            "DSH · {label} · {} · {version} · :{}",
            self.server.profile(),
            self.server.port()
        );
        if let Some(error) = self.server.last_error() {
            line.push_str(" · ");
            line.push_str(error);
        }
        line
    }

    fn tooltip(&self) -> String {
        let label = self.state_label();
        let mut text = format!(
            "DSH · {label} · {} · :{}",
            self.server.profile(),
            self.server.port()
        );
        if self.server.state() == ServerState::Running {
            let minutes = self.server.uptime_secs() / 60;
            if minutes > 0 {
                text.push_str(&format!(" · {minutes}m"));
            }
        }
        if matches!(
            self.server.state(),
            ServerState::Running | ServerState::External
        ) && !self.server.has_token()
        {
            text.push_str(" · ");
            text.push_str(i18n::t(self.lang).no_token);
        }
        if self.server.state() == ServerState::Failed {
            if let Some(error) = self.server.last_error() {
                text.push_str(" · ");
                text.push_str(error);
            }
        }
        text
    }

    fn state_label(&self) -> &'static str {
        let strings = i18n::t(self.lang);
        match self.server.state() {
            ServerState::Stopped => strings.state_stopped,
            ServerState::Starting => strings.state_starting,
            ServerState::Running => strings.state_running,
            ServerState::External => strings.state_external,
            ServerState::Restarting => strings.state_restarting,
            ServerState::Failed => strings.state_failed,
        }
    }

    fn refresh_icon(&mut self, force: bool) {
        let state = match self.server.state() {
            ServerState::Stopped => IconState::Stopped,
            ServerState::Starting => IconState::Starting,
            ServerState::Running => IconState::Running,
            ServerState::External => IconState::External,
            ServerState::Restarting => IconState::Restarting,
            ServerState::Failed => IconState::Failed,
        };
        let has_token = self.server.has_token();
        if force || self.icon_state != Some((state, has_token)) {
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
            let icon = icon::create(state, has_token, size);
            if !icon.is_null() {
                icon::destroy(self.icon);
                self.icon = icon;
                self.icon_state = Some((state, has_token));
            }
        }
        if !self.icon.is_null() {
            win::update_icon(self.hwnd, self.icon, &self.tooltip(), false);
        }
    }
}
