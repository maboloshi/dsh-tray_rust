//! The tray application: state, menu actions and icon refreshes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetSystemMetrics, SM_CXSMICON, SetTimer,
};

use crate::control::{self, Command as ControlCommand};
use crate::dsh::bridge;
use crate::dsh::discover::{self, Endpoint, OtherInstance, OtherReason};
use crate::dsh::left_running;
use crate::dsh::server::{self, Server};
use crate::dsh::token;
use crate::dsh::{update, versions};
use crate::i18n::{self, Lang};
use crate::icon::{self, IconState};
use crate::paths;
use crate::settings::{Settings, UpdateChannel};
use crate::state::ServerState;
use crate::win;
use crate::win::menu::{self, Action};

const TIMER_ID: usize = 1;
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(3);
/// How often to retry the bridge while an adopted instance has no token.
const BRIDGE_RETRY_INTERVAL: Duration = Duration::from_secs(10);

enum UpdateEvent {
    Checked(Result<update::CachedTags, String>),
    Installed {
        version: String,
        result: Result<(), String>,
    },
}

pub struct App {
    pub hwnd: HWND,
    pub settings: Settings,
    pub lang: Lang,
    pub config_path: PathBuf,
    pub warnings: Vec<String>,
    /// Full explanation of the current port conflict; the status line only
    /// carries its one-line summary.
    failure_hint: Option<String>,
    /// A dsh on the port that the tray leaves unmanaged (external adoption is
    /// off). Nothing the tray owns is running, so it cannot stop it on exit.
    unmanaged_external: bool,
    pub server: Server,
    pub icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
    icon_state: Option<(IconState, bool)>,
    pub autostart: bool,
    pending_open: bool,
    last_discovery: Instant,
    port_blocked: bool,
    external_pid: Option<u32>,
    bridge_retry: Option<Instant>,
    rapid_restarts: u32,
    rapid_restart_since: Option<Instant>,
    pub dshvm: Option<versions::Dshvm>,
    pub installed: versions::Installed,
    pub update_tags: Option<update::TagInfo>,
    pub update_target: Option<String>,
    pub update_checking: bool,
    pub update_installing: bool,
    update_events: Arc<Mutex<Option<UpdateEvent>>>,
    control: Option<control::ControlServer>,
}

/// Stable hash of the DSH home + profile, shared by the mutex and pipe name.
pub fn instance_key(settings: &Settings) -> u64 {
    let home = match settings.dsh.home.trim() {
        "" => paths::dsh_home().display().to_string(),
        home => paths::expand(home),
    };
    let mut hasher = DefaultHasher::new();
    home.hash(&mut hasher);
    settings.dsh.profile.hash(&mut hasher);
    hasher.finish()
}

/// Mutex name scoped to "this DSH home + this profile".
pub fn instance_name(settings: &Settings) -> String {
    format!("Local\\dsh-tray-{:016x}", instance_key(settings))
}

/// URL for a dsh the tray does not manage: the live token URL when one is
/// available, otherwise the bare origin the browser may already be signed in to.
fn external_web_url(token: Option<String>, port: u16) -> String {
    token.unwrap_or_else(|| format!("http://127.0.0.1:{port}"))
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
        let dshvm = versions::Dshvm::discover(&settings);
        let installed = versions::read_installed();
        let update_tags = if settings.update.channel == UpdateChannel::Pinned {
            None
        } else {
            update::load_cache()
                .filter(update::is_fresh)
                .map(|cached| cached.tags)
        };
        let update_target = update_tags.as_ref().and_then(|tags| {
            update::upgrade_target(installed.active.as_deref(), tags, settings.update.channel)
        });
        Self {
            hwnd: std::ptr::null_mut(),
            settings,
            lang,
            config_path,
            warnings,
            failure_hint: None,
            unmanaged_external: false,
            server,
            icon: std::ptr::null_mut(),
            icon_state: None,
            autostart: false,
            pending_open: false,
            last_discovery: Instant::now(),
            port_blocked: false,
            external_pid: None,
            bridge_retry: None,
            rapid_restarts: 0,
            rapid_restart_since: None,
            dshvm,
            installed,
            update_tags,
            update_target,
            update_checking: false,
            update_installing: false,
            update_events: Arc::new(Mutex::new(None)),
            control: None,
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
        match control::ControlServer::start(self.hwnd, &self.settings) {
            Ok(server) => self.control = Some(server),
            Err(error) => self.warnings.push(format!("control: {error}")),
        }
        self.server.poll();
        self.refresh_icon(false);
        self.discover_external(false);

        if self.settings.dsh.auto_start && self.server.state() == ServerState::Stopped {
            let _ = self.start_with_notice(false);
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
        self.retry_bridge();
    }

    /// Token for an instance the tray did not start: bridge first, cache second.
    /// The bridge is the only holder of a live token, so a restarted service
    /// gets a fresh one; the DPAPI cache covers a restarted tray.
    fn adopt_token(&self, instance: &discover::DshInstance) -> Option<String> {
        bridge::session_url(instance).or_else(|| token::load_for(instance))
    }

    /// An adopted service usually starts before the tray can see it, so the
    /// bridge may answer only a few seconds later.
    fn retry_bridge(&mut self) {
        if self.server.state() != ServerState::External || self.server.has_token() {
            return;
        }
        let now = Instant::now();
        if self
            .bridge_retry
            .is_some_and(|last| now.duration_since(last) < BRIDGE_RETRY_INTERVAL)
        {
            return;
        }
        self.bridge_retry = Some(now);
        let Some(pid) = self.external_pid else {
            return;
        };
        let instance = discover::DshInstance {
            pid,
            port: self.server.port(),
            created: discover::process_created(pid),
        };
        if let Some(url) = bridge::session_url(&instance) {
            self.server.mark_external(&instance, Some(url));
            self.refresh_icon(true);
        }
    }

    /// Adopt a dsh the tray did not start. Opt-in: with `dsh.allow_external`
    /// off, a foreign instance stays unmanaged and the port is reported as
    /// taken, though "Open Web UI" still reaches it. The one exception is the
    /// service this tray left running on "exit tray".
    fn adopt_external(
        &mut self,
        instance: &discover::DshInstance,
        notify: bool,
    ) -> Result<(), String> {
        let left_by_us = left_running::take().is_some_and(|left| left.matches(instance));
        if left_by_us {
            // "Exit tray (keep service)" left this process running: take it
            // back into a job so stop/restart work again instead of showing a
            // read-only external instance.
            let token = self.adopt_token(instance);
            let version = crate::dsh::target::resolve(&self.settings)
                .ok()
                .and_then(|target| target.version);
            if self.server.adopt(instance, token, version) {
                self.port_blocked = false;
                self.external_pid = None;
                self.refresh_icon(true);
                return Ok(());
            }
        }
        if !self.settings.dsh.allow_external && !left_by_us {
            let blocked = i18n::external_not_adopted(self.lang, instance.port, instance.pid);
            self.unmanaged_external = true;
            return Err(self.report_port_taken(blocked, notify));
        }
        self.port_blocked = false;
        self.external_pid = Some(instance.pid);
        let url = self.adopt_token(instance);
        self.server.mark_external(instance, url);
        self.refresh_icon(true);
        Ok(())
    }

    pub fn open_ui(&mut self) {
        match self.server.state() {
            ServerState::Running => self.open_now(),
            ServerState::External => {
                if !self.server.has_token() {
                    win::warning(i18n::t(self.lang).external_open_hint);
                }
                self.open_now();
            }
            ServerState::Stopped | ServerState::Failed => {
                // A listener the tray will not adopt is still viewable; only
                // the service operations stay unavailable.
                if self.open_unmanaged_external() {
                    return;
                }
                self.pending_open = true;
                // A blocked port must not leave a pending open that fires the
                // next time some later start succeeds.
                if self.start_with_notice(true).is_err() {
                    self.pending_open = false;
                }
            }
            _ => self.pending_open = true,
        }
    }

    /// Open a dsh the tray does not own, looking its token up on demand. False
    /// when the port holds no dsh.
    fn open_unmanaged_external(&mut self) -> bool {
        let Some(url) = self.unmanaged_external_url() else {
            return false;
        };
        let _ = win::shell::open(&url);
        true
    }

    /// The Web UI of a dsh the tray does not manage: bridge first, token cache
    /// second, bare origin last. This is why "Open Web UI" works even with
    /// `dsh.allow_external` off; nothing is adopted or polled in the background.
    fn unmanaged_external_url(&self) -> Option<String> {
        if self.server.state().is_owned() {
            return None;
        }
        let port = self.settings.dsh.port;
        match discover::inspect(&self.settings, port) {
            Endpoint::Dsh(instance) => Some(external_web_url(self.adopt_token(&instance), port)),
            _ => None,
        }
    }

    pub fn start(&mut self) {
        let _ = self.start_with_notice(true);
    }

    fn start_with_notice(&mut self, notify: bool) -> Result<(), String> {
        if self.server.state().is_active() {
            return Ok(());
        }
        self.rapid_restarts = 0;
        self.rapid_restart_since = None;
        // An occupied port is never assumed to be dsh: fingerprint it first.
        if server::port_open(self.settings.dsh.port) {
            match discover::inspect(&self.settings, self.settings.dsh.port) {
                Endpoint::Free => {}
                Endpoint::Dsh(instance) => {
                    self.adopt_external(&instance, notify)?;
                    return Ok(());
                }
                Endpoint::Other(other) => {
                    return Err(self.report_conflict(&other, notify));
                }
            }
        }
        match Server::start(&self.settings) {
            Ok(server) => {
                self.port_blocked = false;
                self.external_pid = None;
                self.server = server;
                self.refresh_icon(true);
                Ok(())
            }
            Err(error) => {
                self.port_blocked = false;
                if notify {
                    win::fatal(&error);
                }
                Err(error)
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
                let _ = self.adopt_external(&instance, false);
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
                if !self.settings.dsh.allow_external {
                    // The refusal is already recorded; do not repeat it every
                    // 3 s poll while the same instance stays on the port.
                    if !self.port_blocked || self.server.state() != ServerState::Failed {
                        let _ = self.adopt_external(&instance, notify);
                    }
                    return;
                }
                if self.server.state() != ServerState::External
                    || self.server.port() != instance.port
                {
                    let _ = self.adopt_external(&instance, notify);
                }
            }
            Endpoint::Other(other) => {
                if !self.port_blocked || self.server.state() != ServerState::Failed {
                    self.report_conflict(&other, notify);
                }
            }
        }
    }

    fn report_conflict(&mut self, other: &OtherInstance, notify: bool) -> String {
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
        let blocked = i18n::port_conflict(self.lang, other.port, other.pid, name, reason);
        self.report_port_taken(blocked, notify)
    }

    /// Record that the port is not available to the tray and show why.
    fn report_port_taken(&mut self, blocked: i18n::Blocked, notify: bool) -> String {
        self.port_blocked = true;
        self.external_pid = None;
        self.failure_hint = Some(blocked.hint.clone());
        self.server.mark_failed(blocked.summary.clone());
        self.refresh_icon(true);
        let detail = format!("{}\n\n{}", blocked.summary, blocked.hint);
        if notify {
            win::warning(&detail);
        }
        detail
    }

    /// The wrapped explanation shown under the status line in the menu.
    pub fn failure_hint(&self) -> Option<&str> {
        self.failure_hint.as_deref()
    }

    /// True while the port holds a dsh the tray does not manage, so "exit and
    /// stop service" would stop nothing.
    pub fn has_unmanaged_external(&self) -> bool {
        self.unmanaged_external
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
        let _ = self.start_with_notice(true);
    }

    fn use_version(&mut self, index: usize) {
        let Some(version) = self.installed.versions.get(index).cloned() else {
            return;
        };
        if self.installed.active.as_deref() == Some(version.as_str()) {
            return;
        }
        let strings = i18n::t(self.lang);
        let Some(dshvm) = self.dshvm.clone() else {
            win::warning(strings.no_dshvm);
            return;
        };
        match dshvm.switch(&version) {
            Ok(()) => {
                self.installed = versions::read_installed();
                self.refresh_update_target();
                if self.server.state().is_owned() {
                    self.restart();
                } else if self.server.state() == ServerState::External {
                    win::warning(strings.external_version_hint);
                }
            }
            Err(error) => {
                win::warning(&format!("{}\n\n{error}", strings.switch_failed));
            }
        }
    }

    fn check_update(&mut self) {
        if self.update_checking || self.update_installing {
            return;
        }
        let strings = i18n::t(self.lang);
        if self.dshvm.is_none() {
            win::warning(strings.no_dshvm);
            return;
        }
        if self.settings.update.channel == UpdateChannel::Pinned {
            return;
        }
        self.update_checking = true;
        let events = Arc::clone(&self.update_events);
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let result = update::check();
            if let Ok(mut slot) = events.lock() {
                *slot = Some(UpdateEvent::Checked(result));
            }
            win::post_update_event(hwnd as HWND);
        });
    }

    fn install_update(&mut self) {
        if self.update_checking || self.update_installing {
            return;
        }
        let strings = i18n::t(self.lang);
        let Some(version) = self.update_target.clone() else {
            return;
        };
        let Some(dshvm) = self.dshvm.clone() else {
            win::warning(strings.no_dshvm);
            return;
        };
        self.update_installing = true;
        let events = Arc::clone(&self.update_events);
        let log = paths::log_dir().join("update.log");
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let result = update::install_and_switch(&dshvm, &version, &log);
            if let Ok(mut slot) = events.lock() {
                *slot = Some(UpdateEvent::Installed { version, result });
            }
            win::post_update_event(hwnd as HWND);
        });
    }

    pub fn on_update_event(&mut self) {
        let event = self
            .update_events
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let Some(event) = event else {
            return;
        };
        let strings = i18n::t(self.lang);
        match event {
            UpdateEvent::Checked(Ok(cached)) => {
                self.update_checking = false;
                self.update_tags = Some(cached.tags);
                self.refresh_update_target();
                match &self.update_target {
                    Some(target) => {
                        win::about(
                            self.hwnd,
                            &format!("{}\n\n{target}", strings.update_available),
                        );
                    }
                    None => win::about(self.hwnd, strings.up_to_date),
                }
            }
            UpdateEvent::Checked(Err(error)) => {
                self.update_checking = false;
                win::warning(&format!("{}\n\n{error}", strings.check_failed));
            }
            UpdateEvent::Installed { version, result } => {
                self.update_installing = false;
                match result {
                    Ok(()) => {
                        self.installed = versions::read_installed();
                        self.refresh_update_target();
                        if self.server.state().is_owned() {
                            self.restart();
                        } else if self.server.state() == ServerState::External {
                            win::warning(strings.external_version_hint);
                        }
                        win::about(
                            self.hwnd,
                            &format!("{}\n\n{version}", strings.update_installed),
                        );
                    }
                    Err(error) => {
                        win::warning(&format!("{} {version}\n\n{error}", strings.update_failed));
                    }
                }
            }
        }
    }

    fn refresh_update_target(&mut self) {
        let active = self
            .installed
            .active
            .clone()
            .or_else(|| self.server.version().map(str::to_string));
        self.update_target = if self.settings.update.channel == UpdateChannel::Pinned {
            None
        } else {
            self.update_tags.as_ref().and_then(|tags| {
                update::upgrade_target(active.as_deref(), tags, self.settings.update.channel)
            })
        };
    }

    pub fn on_control(&mut self) {
        let requests: Vec<_> = match self.control.as_ref() {
            Some(server) => std::iter::from_fn(|| server.try_recv().ok()).collect(),
            None => Vec::new(),
        };
        for request in requests {
            let response = self.handle_control(request.command);
            let _ = request.reply.send(response);
        }
    }

    fn handle_control(&mut self, command: ControlCommand) -> String {
        match command {
            ControlCommand::Status => control::status_response(self),
            ControlCommand::Open => {
                match self.server.state() {
                    ServerState::Running | ServerState::External => self.open_now(),
                    _ => {
                        if self.open_unmanaged_external() {
                            return control::ok_response();
                        }
                        self.pending_open = true;
                        if let Err(error) = self.start_with_notice(false) {
                            self.pending_open = false;
                            return control::error_response(&error);
                        }
                    }
                }
                control::ok_response()
            }
            ControlCommand::Start => match self.start_with_notice(false) {
                Ok(()) => control::ok_response(),
                Err(error) => control::error_response(&error),
            },
            ControlCommand::Stop => {
                if self.server.state() == ServerState::External {
                    return control::error_response("external instance is read-only");
                }
                self.stop();
                control::ok_response()
            }
            ControlCommand::Restart => {
                if self.server.state() == ServerState::External {
                    return control::error_response("external instance is read-only");
                }
                if self.server.state().is_owned() {
                    self.rapid_restarts = 0;
                    self.rapid_restart_since = None;
                    self.server.stop();
                }
                match self.start_with_notice(false) {
                    Ok(()) => control::ok_response(),
                    Err(error) => control::error_response(&error),
                }
            }
            ControlCommand::Quit { keep_server } => {
                self.quit(keep_server);
                control::ok_response()
            }
        }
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
            Action::UseVersion(index) => self.use_version(index),
            Action::CheckUpdate => self.check_update(),
            Action::InstallUpdate => self.install_update(),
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
        let _ = win::shell::open(&self.server.url());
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
            let _ = win::shell::open(&path.display().to_string());
        } else {
            self.open_log_folder();
        }
    }

    fn open_log_folder(&mut self) {
        let _ = win::shell::open(&paths::log_dir().display().to_string());
    }

    fn open_config(&mut self) {
        let path = self.config_path.clone();
        if !path.exists() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(error) = std::fs::write(&path, crate::settings::sample_config(self.lang)) {
                let strings = i18n::t(self.lang);
                win::warning(&format!(
                    "{}\n\n{}\n{error}",
                    strings.open_config_failed,
                    path.display()
                ));
                return;
            }
        }
        let target = path.display().to_string();
        // A `.yml` extension often has no real handler (only the shell's
        // "choose an app" picker), so open in Notepad rather than do nothing.
        if win::shell::open_text(&target, "notepad.exe").is_err() {
            let strings = i18n::t(self.lang);
            win::warning(&format!(
                "{}\n\n{}",
                strings.open_config_failed,
                path.display()
            ));
        }
    }

    fn open_dsh_home(&mut self) {
        let home = match self.settings.dsh.home.trim() {
            "" => paths::dsh_home(),
            home => PathBuf::from(paths::expand(home)),
        };
        let _ = win::shell::open(&home.display().to_string());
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
            self.remember_left_running();
            self.server.detach();
        } else {
            left_running::forget();
            self.server.stop();
        }
        unsafe { DestroyWindow(self.hwnd) };
    }

    /// "Exit tray (keep service)" leaves a dsh the next tray instance must still
    /// recognize as its own, even with `dsh.allow_external` off. Only a service
    /// this tray owns is recorded; an adopted external instance is not.
    fn remember_left_running(&mut self) {
        if !self.server.state().is_owned() {
            return;
        }
        let (Some(pid), Some(created)) = (self.server.pid(), self.server.created()) else {
            return;
        };
        left_running::remember(&discover::DshInstance {
            pid,
            port: self.server.port(),
            created: Some(created),
        });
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
        // The hint belongs to a failed attempt; drop it once the state moves on.
        if self.server.state() != ServerState::Failed {
            self.failure_hint = None;
            self.unmanaged_external = false;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unmanaged_instance_opens_its_token_url_or_the_bare_origin() {
        assert_eq!(
            external_web_url(Some("http://127.0.0.1:3080/?token=t".to_string()), 3080),
            "http://127.0.0.1:3080/?token=t"
        );
        assert_eq!(external_web_url(None, 3080), "http://127.0.0.1:3080");
    }
}
