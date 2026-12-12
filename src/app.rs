//! The tray application: state, menu actions and icon refreshes.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetSystemMetrics, SM_CXSMICON, SetTimer,
};

use crate::control::{self, Command as ControlCommand};
use crate::dsh::bridge;
use crate::dsh::discover::{self, Endpoint, OtherInstance, OtherReason};
use crate::dsh::server::{self, Server};
use crate::dsh::target;
use crate::dsh::token;
use crate::dsh::{update, versions};
use crate::i18n::{self, Lang};
use crate::icon::{self, IconState};
use crate::paths::InstancePaths;
use crate::settings::{Settings, UpdateChannel};
use crate::state::ServerState;
use crate::win;
use crate::win::menu::{self, Action};

#[link(name = "imm32")]
unsafe extern "system" {
    /// `TRUE` on success. Disables the IME for one thread; call it before that
    /// thread creates its first window.
    fn ImmDisableIME(id_thread: u32) -> i32;
}

const TIMER_ID: usize = 1;
const DISCOVERY_INTERVAL: Duration = Duration::from_secs(3);
/// How often to retry the bridge/DPAPI token for a running instance without one.
const TOKEN_RETRY_INTERVAL: Duration = Duration::from_secs(10);
/// How long a freshly ready service may still be about to print its token URL
/// before the browser falls back to the bare origin. `dsh web` prints that line
/// only after its plugin loader settles, which trails the listening port.
const OPEN_TOKEN_GRACE: Duration = Duration::from_secs(2);
/// Retry a failed fingerprint after this long; the first probe may have raced a
/// still-starting service.
const CONFLICT_RETRY_INTERVAL: Duration = Duration::from_secs(30);

enum UpdateEvent {
    Checked {
        result: Result<update::CachedTags, update::UpdateError>,
        /// The source this result came from: a reload may have switched it
        /// while the request was in flight.
        registry: String,
    },
    Installed {
        version: String,
        result: Result<(), String>,
    },
}

struct TokenLookup {
    pid: u32,
    url: Option<String>,
}

/// What a reloaded `tray.yml` cannot apply in place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ReloadPlan {
    /// `dsh.command` / `node` / `port` / `args` / `start_timeout_ms` changed:
    /// the next start uses them, the running child does not.
    service: bool,
    /// `dsh.home` / `dsh.profile` changed: they name the mutex, control pipe,
    /// token cache and log directory, so only a new tray process may adopt them.
    identity: bool,
}

struct ReloadReport {
    plan: ReloadPlan,
    warnings: Vec<String>,
    error: Option<String>,
}

/// Split a config change into "applies now" and "wait for a later start".
fn plan_reload(current: &Settings, next: &Settings) -> ReloadPlan {
    // Compare the raw fields: the effective home can also move when dshvm
    // switches `active-data.txt`, and that is not a `tray.yml` edit.
    let identity = current.dsh.home.trim() != next.dsh.home.trim()
        || target::profile(current) != target::profile(next);
    let service = current.dsh.command != next.dsh.command
        || current.dsh.node != next.dsh.node
        || current.dsh.port != next.dsh.port
        || current.dsh.args != next.dsh.args
        || current.dsh.start_timeout_ms != next.dsh.start_timeout_ms;
    ReloadPlan { service, identity }
}

/// Keep the identity the running tray was built around; the rest of `next` is
/// adopted as-is.
fn keep_identity(current: &Settings, mut next: Settings) -> Settings {
    next.dsh.home = current.dsh.home.clone();
    next.dsh.profile = current.dsh.profile.clone();
    next
}

/// Fresh cached dist-tags for the configured source, if there are any.
fn cached_update_tags(settings: &Settings) -> Option<update::TagInfo> {
    if settings.update.channel == UpdateChannel::Pinned {
        return None;
    }
    update::load_cache(&settings.update.registry)
        .filter(update::is_fresh)
        .map(|cached| cached.tags)
}

pub struct App {
    pub hwnd: HWND,
    pub settings: Settings,
    pub lang: Lang,
    pub config_path: PathBuf,
    pub warnings: Vec<String>,
    pub paths: InstancePaths,
    /// Full explanation of the current port conflict or unmanaged instance;
    /// the status line only carries its one-line summary.
    failure_hint: Option<String>,
    /// The port is held by a non-dsh program (not merely an unmanaged dsh).
    port_blocked: bool,
    conflict_pid: Option<u32>,
    conflict_retry_at: Option<Instant>,
    hidden: bool,
    icon_registered: bool,
    pub server: Server,
    pub icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON,
    icon_state: Option<(IconState, bool)>,
    pub autostart: bool,
    pending_open: bool,
    /// When the service most recently became ready (`Running` / `External`).
    /// `pending_open` measures its token wait from here, not from the click.
    ready_since: Option<Instant>,
    last_discovery: Instant,
    last_tooltip_refresh: Instant,
    discovery_running: bool,
    discovery_result: Arc<Mutex<Option<Endpoint>>>,
    token_retry: Option<Instant>,
    token_lookup_running: bool,
    token_result: Arc<Mutex<Option<TokenLookup>>>,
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

/// Stable hash of the effective DSH home + profile, shared by the mutex and
/// pipe name. Uses a fixed algorithm: the standard library's `DefaultHasher` is
/// explicitly not stable across releases, and these names outlive a reboot.
pub fn instance_key(settings: &Settings) -> u64 {
    let home = target::home_or_default(settings)
        .to_string_lossy()
        .to_ascii_lowercase();
    let profile = target::profile(settings);
    let mut bytes = home.into_bytes();
    bytes.push(0);
    bytes.extend_from_slice(profile.as_bytes());
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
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

/// Whether the browser should wait a moment longer: a service that just became
/// ready may still be about to print its authenticated URL, and `dsh` prints it
/// only after its plugin loader settles — the listening port runs ahead.
///
/// A token that already arrived, or one that never arrives (a long-running
/// instance, `--print-url` off), must not add delay, so the wait is bounded and
/// starts at readiness.
fn opening_waits_for_token(has_token: bool, ready_since: Option<Instant>, now: Instant) -> bool {
    !has_token && ready_since.is_some_and(|at| now.saturating_duration_since(at) < OPEN_TOKEN_GRACE)
}

pub fn run(
    settings: Settings,
    config_path: PathBuf,
    warnings: Vec<String>,
    lang: Lang,
) -> Result<(), String> {
    // This process has no text input of its own: the message window is never
    // shown, and the menu/message boxes are read-only. Disabling the IME for
    // the UI thread before the first window exists keeps the whole text-input
    // stack (Sogou/TSF IME DLLs and their input contexts) out of the process.
    // DeskPins uses the same call to keep ~40 MB out of its engine thread.
    unsafe {
        ImmDisableIME(GetCurrentThreadId());
    }
    win::apply_background_memory_policy();
    let paths = InstancePaths::new(instance_key(&settings));
    let mut app = Box::new(App::new(settings, config_path, warnings, lang, paths));
    let pointer = app.as_mut() as *mut App;
    let hwnd = win::create_message_window(pointer, lang)?;
    app.hwnd = hwnd;
    app.init()?;
    win::run_message_loop();
    drop(app);
    Ok(())
}

impl App {
    fn new(
        settings: Settings,
        config_path: PathBuf,
        warnings: Vec<String>,
        lang: Lang,
        paths: InstancePaths,
    ) -> Self {
        let server = Server::stopped(&settings, paths.clone(), lang);
        let dshvm = versions::Dshvm::discover(&settings);
        let installed = versions::read_installed();
        let update_tags = cached_update_tags(&settings);
        let update_target = update_tags.as_ref().and_then(|tags| {
            update::upgrade_target(installed.active.as_deref(), tags, settings.update.channel)
        });
        Self {
            hwnd: std::ptr::null_mut(),
            settings,
            lang,
            config_path,
            warnings,
            paths,
            failure_hint: None,
            port_blocked: false,
            conflict_pid: None,
            conflict_retry_at: None,
            hidden: false,
            icon_registered: false,
            server,
            icon: std::ptr::null_mut(),
            icon_state: None,
            autostart: false,
            pending_open: false,
            ready_since: None,
            last_discovery: Instant::now(),
            last_tooltip_refresh: Instant::now(),
            discovery_running: false,
            discovery_result: Arc::new(Mutex::new(None)),
            token_retry: None,
            token_lookup_running: false,
            token_result: Arc::new(Mutex::new(None)),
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
        self.icon_registered = win::add_icon(self.hwnd, self.icon, &self.tooltip());
        if !self.icon_registered {
            // Explorer may not be ready yet during sign-in. Keep running and
            // retry from `tick` instead of failing the whole app.
            self.warnings
                .push(i18n::t(self.lang).tray_icon_failed.to_string());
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
        if self.settings.ui.open_on_start {
            match self.server.state() {
                ServerState::Running
                | ServerState::External
                | ServerState::Starting
                | ServerState::Restarting => self.request_open(),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn tick(&mut self) {
        let before = self.server.state();
        self.server.poll();
        let after = self.server.state();
        if matches!(after, ServerState::Running | ServerState::External) {
            self.ready_since.get_or_insert_with(Instant::now);
        } else {
            self.ready_since = None;
        }
        if before != after {
            self.refresh_icon(false);
        }
        if !self.hidden
            && self
                .icon_state
                .is_some_and(|(_, had_token)| had_token != self.server.has_token())
        {
            // The token can arrive after `Starting -> Running`; keep the center
            // dot and the "no login token" tooltip honest.
            self.refresh_icon(false);
        }
        if !self.hidden && self.last_tooltip_refresh.elapsed() >= Duration::from_secs(60) {
            self.last_tooltip_refresh = Instant::now();
            // The icon itself is cached; this refreshes the uptime tooltip.
            self.refresh_icon(false);
        }
        if self.hidden && !after.is_owned() {
            // Keep the tray out of sight only while it still owns the service
            // it is keeping alive. A hidden tray whose service turned external
            // (or went away) has nothing left to keep and must not stay
            // unreachable (D28).
            self.show_tray();
        }
        if !self.icon_registered && !self.hidden {
            self.icon_registered = win::add_icon(self.hwnd, self.icon, &self.tooltip());
            if self.icon_registered {
                self.refresh_icon(true);
            }
        }
        if self.pending_open
            && !self.hidden
            && matches!(after, ServerState::Running | ServerState::External)
            && !opening_waits_for_token(self.server.has_token(), self.ready_since, Instant::now())
        {
            self.cancel_open();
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
        self.retry_token();
    }

    /// Put the tray icon back after a second launch or after a hidden host
    /// noticed that the service is gone.
    fn show_tray(&mut self) {
        if !self.hidden {
            return;
        }
        self.hidden = false;
        self.icon_registered = win::add_icon(self.hwnd, self.icon, &self.tooltip());
        if self.icon_registered {
            self.refresh_icon(true);
        }
    }

    /// "Hide tray (keep service)": the UI goes away but the process, the Job and
    /// the stdout pipes stay alive. This is what keeps the service from dying of
    /// EPIPE on its next log line. Only valid while the tray owns that service:
    /// an external instance has no Job or pipe of ours to keep (D28).
    fn hide_tray(&mut self) {
        if self.hidden {
            return;
        }
        win::remove_icon(self.hwnd);
        self.hidden = true;
        self.icon_registered = false;
        // The icon is gone; the process only has to keep the Job and pipes
        // alive, so release its physical pages until it is shown again.
        win::trim_working_set();
    }

    /// Token for an instance the tray did not start: bridge first, cache second.
    /// The bridge is the only holder of a live token, so a restarted service
    /// gets a fresh one; the DPAPI cache covers a restarted tray.
    fn adopt_token(&self, instance: &discover::DshInstance) -> Option<String> {
        bridge::session_url(instance).or_else(|| token::load_for(&self.paths.session(), instance))
    }

    /// Resolve a token off the UI thread. Used for owned instances whose stdout
    /// did not yield one (a self-restart replacement) and for external ones.
    fn retry_token(&mut self) {
        let state = self.server.state();
        if !matches!(state, ServerState::Running | ServerState::External)
            || self.server.has_token()
            || self.token_lookup_running
        {
            return;
        }
        let now = Instant::now();
        if self
            .token_retry
            .is_some_and(|last| now.duration_since(last) < TOKEN_RETRY_INTERVAL)
        {
            return;
        }
        let (Some(pid), Some(created)) = (self.server.pid(), self.server.created()) else {
            return;
        };
        self.token_retry = Some(now);
        self.token_lookup_running = true;
        let instance = discover::DshInstance {
            pid,
            port: self.server.port(),
            created: Some(created),
        };
        let session = self.paths.session();
        let events = Arc::clone(&self.token_result);
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let url =
                bridge::session_url(&instance).or_else(|| token::load_for(&session, &instance));
            if let Ok(mut slot) = events.lock() {
                *slot = Some(TokenLookup { pid, url });
            }
            win::post_token_event(hwnd as HWND);
        });
    }

    pub fn on_token_event(&mut self) {
        self.token_lookup_running = false;
        let result = self
            .token_result
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let Some(result) = result else {
            return;
        };
        if self.server.pid() != Some(result.pid) {
            self.token_retry = None;
            return;
        }
        if let Some(url) = result.url {
            self.server.set_token(Some(url));
            self.refresh_icon(true);
        }
    }

    /// Adopt a dsh the tray did not start. Opt-in: with `dsh.allow_external`
    /// off, a foreign instance stays unmanaged and the port is reported as
    /// taken, though "Open Web UI" still reaches it.
    fn adopt_external(
        &mut self,
        instance: &discover::DshInstance,
        notify: bool,
    ) -> Result<(), String> {
        if !self.settings.dsh.allow_external {
            let blocked = i18n::external_not_adopted(self.lang, instance.port, instance.pid);
            self.port_blocked = false;
            self.conflict_pid = Some(instance.pid);
            self.failure_hint = Some(blocked.hint.clone());
            self.server
                .mark_unmanaged(instance, blocked.summary.clone());
            self.refresh_icon(true);
            let detail = format!("{}\n\n{}", blocked.summary, blocked.hint);
            if notify {
                win::warning(&detail);
            }
            return Err(detail);
        }
        self.port_blocked = false;
        self.conflict_pid = None;
        // Never make the UI thread wait for the bridge: adopt now, let the
        // async token retry fill the URL in. The DPAPI cache is cheap enough.
        let url = token::load_for(&self.paths.session(), instance);
        self.token_retry = None;
        self.server.mark_external(instance, url);
        self.refresh_icon(true);
        Ok(())
    }

    /// Take an expected self-restart replacement, regardless of
    /// `dsh.allow_external`: it appeared on the port we owned during our own
    /// restart window.
    fn adopt_replacement(&mut self, instance: &discover::DshInstance) -> bool {
        let version = target::resolve(&self.settings, self.lang)
            .ok()
            .and_then(|target| target.version);
        let token = token::load_for(&self.paths.session(), instance);
        if self.server.adopt(instance, token, version) {
            self.port_blocked = false;
            self.conflict_pid = None;
            self.token_retry = None;
            self.refresh_icon(true);
            true
        } else {
            false
        }
    }

    pub fn open_ui(&mut self) {
        match self.server.state() {
            ServerState::Running => {
                // A click that lands between "port up" and "token line" must not
                // hand the browser a bare 401 URL.
                if opening_waits_for_token(
                    self.server.has_token(),
                    self.ready_since,
                    Instant::now(),
                ) {
                    self.request_open();
                } else {
                    self.open_now();
                }
            }
            ServerState::External => {
                if !self.server.has_token() {
                    win::warning(i18n::t(self.lang).external_open_hint);
                }
                self.open_now();
            }
            ServerState::Unmanaged => {
                if !self.open_unmanaged_external() {
                    self.server.mark_stopped();
                    self.request_open();
                    if self.start_with_notice(true).is_err() {
                        self.cancel_open();
                    }
                }
            }
            ServerState::Stopped | ServerState::Failed => {
                // A listener the tray will not adopt is still viewable; only
                // the service operations stay unavailable.
                if self.open_unmanaged_external() {
                    return;
                }
                self.request_open();
                // A blocked port must not leave a pending open that fires the
                // next time some later start succeeds.
                if self.start_with_notice(true).is_err() {
                    self.cancel_open();
                }
            }
            _ => self.request_open(),
        }
    }

    /// Ask for the Web UI to be opened once the service is usable. The wait is
    /// measured from readiness, not from this request: a cold start outlasts any
    /// fixed delay, and the token line arrives only after the port is up.
    fn request_open(&mut self) {
        if !self.pending_open {
            self.pending_open = true;
        }
    }

    fn cancel_open(&mut self) {
        self.pending_open = false;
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
            Endpoint::Dsh(instance) => {
                Some(external_web_url(self.adopt_token(&instance), instance.port))
            }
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
        match Server::start(&self.settings, self.paths.clone(), self.lang) {
            Ok(server) => {
                self.port_blocked = false;
                self.conflict_pid = None;
                self.server = server;
                self.refresh_icon(true);
                Ok(())
            }
            Err(error) => {
                self.port_blocked = false;
                self.conflict_pid = None;
                self.server.mark_failed(error.clone());
                self.refresh_icon(true);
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
            if let Some(instance) = discover::match_listener(self.server.profile(), preferred) {
                if !self.adopt_replacement(&instance) {
                    let blocked =
                        i18n::external_not_adopted(self.lang, instance.port, instance.pid);
                    self.failure_hint = Some(blocked.hint);
                    self.conflict_pid = Some(instance.pid);
                    self.server.mark_unmanaged(&instance, blocked.summary);
                    self.refresh_icon(true);
                }
                return;
            }
        }

        match Server::start_at(&self.settings, preferred, self.paths.clone(), self.lang) {
            Ok(server) => {
                self.port_blocked = false;
                self.conflict_pid = None;
                self.server = server;
                self.refresh_icon(true);
            }
            Err(error) => {
                self.server.mark_failed(error);
                self.refresh_icon(true);
            }
        }
    }

    /// Poll discovery only when no child is owned. The probe runs off the UI
    /// thread; a conflict is remembered until the port frees up or its pid
    /// changes, so a hostile listener cannot stall the tray.
    fn maybe_discover(&mut self) {
        if self.server.state().is_owned() {
            return;
        }
        if self.last_discovery.elapsed() < DISCOVERY_INTERVAL {
            return;
        }
        let port = self.settings.dsh.port;
        let state = self.server.state();

        if !server::port_open(port) {
            self.last_discovery = Instant::now();
            self.reset_port();
            return;
        }

        let pid = discover::listener_pid(port);
        let now = Instant::now();
        let retry_conflict = self.conflict_retry_at.is_some_and(|at| now >= at);
        let should_probe = match state {
            ServerState::Stopped => true,
            ServerState::External | ServerState::Unmanaged => pid != self.server.pid(),
            ServerState::Failed if self.port_blocked => pid != self.conflict_pid || retry_conflict,
            _ => false,
        };
        if !should_probe || self.discovery_running {
            return;
        }
        self.last_discovery = now;
        self.discovery_running = true;
        let settings = self.settings.clone();
        let events = Arc::clone(&self.discovery_result);
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let endpoint = discover::inspect(&settings, port);
            if let Ok(mut slot) = events.lock() {
                *slot = Some(endpoint);
            }
            win::post_discovery_event(hwnd as HWND);
        });
    }

    pub fn on_discovery_event(&mut self) {
        self.discovery_running = false;
        let endpoint = self
            .discovery_result
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let Some(endpoint) = endpoint else {
            return;
        };
        if self.server.state().is_owned() {
            return;
        }
        self.apply_endpoint(endpoint, false);
    }

    fn discover_external(&mut self, notify: bool) {
        if self.server.state().is_owned() {
            return;
        }
        let port = self.settings.dsh.port;
        if !server::port_open(port) {
            self.reset_port();
            return;
        }
        let endpoint = discover::inspect(&self.settings, port);
        self.apply_endpoint(endpoint, notify);
    }

    fn apply_endpoint(&mut self, endpoint: Endpoint, notify: bool) {
        match endpoint {
            Endpoint::Free => self.reset_port(),
            Endpoint::Dsh(instance) => {
                let same =
                    self.server.pid() == Some(instance.pid) && self.server.port() == instance.port;
                let already = if self.settings.dsh.allow_external {
                    self.server.state() == ServerState::External && same
                } else {
                    self.server.state() == ServerState::Unmanaged && same
                };
                if !already {
                    let _ = self.adopt_external(&instance, notify);
                }
            }
            Endpoint::Other(other) => {
                self.conflict_retry_at = Some(Instant::now() + CONFLICT_RETRY_INTERVAL);
                if self.server.state() != ServerState::Failed
                    || self.conflict_pid != Some(other.pid)
                {
                    self.report_conflict(&other, notify);
                }
            }
        }
    }

    fn reset_port(&mut self) {
        let state = self.server.state();
        let interesting = matches!(state, ServerState::External | ServerState::Unmanaged)
            || (state == ServerState::Failed && self.port_blocked);
        self.port_blocked = false;
        self.conflict_pid = None;
        self.conflict_retry_at = None;
        if interesting {
            self.server.mark_stopped();
            self.refresh_icon(true);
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
        self.port_blocked = true;
        self.conflict_pid = Some(other.pid);
        self.conflict_retry_at = Some(Instant::now() + CONFLICT_RETRY_INTERVAL);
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
        if let Some(hint) = self.failure_hint.as_deref() {
            return Some(hint);
        }
        // A plain start failure carries no port-conflict hint of its own: use
        // the recorded reason so the menu can wrap it instead of stretching one
        // row across the screen.
        if self.server.state() == ServerState::Failed {
            return self.server.last_error();
        }
        None
    }

    pub fn stop(&mut self) {
        if self.server.state().is_owned() {
            self.server.stop();
            self.port_blocked = false;
            self.conflict_pid = None;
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
                } else if matches!(
                    self.server.state(),
                    ServerState::External | ServerState::Unmanaged
                ) {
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
        let registry = self.settings.update.registry.clone();
        let proxy = self.settings.update.proxy.clone();
        std::thread::spawn(move || {
            let result = update::check(&registry, &proxy);
            if let Ok(mut slot) = events.lock() {
                *slot = Some(UpdateEvent::Checked { result, registry });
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
        let log = self.paths.update_log();
        let hwnd = self.hwnd as isize;
        let registry = self.settings.update.registry.clone();
        let proxy = self.settings.update.proxy.clone();
        std::thread::spawn(move || {
            let result = update::install_and_switch(&dshvm, &version, &registry, &proxy, &log);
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
            UpdateEvent::Checked {
                result: Ok(cached),
                registry,
            } if registry == self.settings.update.registry => {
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
            UpdateEvent::Checked {
                result: Err(error),
                registry,
            } if registry == self.settings.update.registry => {
                self.update_checking = false;
                let proxy = i18n::proxy_label(self.lang, &self.settings.update.proxy);
                let body =
                    i18n::update_failure(self.lang, &error, &self.settings.update.registry, &proxy);
                win::warning(&format!("{}\n\n{body}", strings.check_failed));
            }
            UpdateEvent::Checked { .. } => {
                // The registry changed while this check was running; its answer
                // describes the old source and must not be shown as the new one.
                self.update_checking = false;
            }
            UpdateEvent::Installed { version, result } => {
                self.update_installing = false;
                match result {
                    Ok(()) => {
                        self.installed = versions::read_installed();
                        self.refresh_update_target();
                        if self.server.state().is_owned() {
                            self.restart();
                        } else if matches!(
                            self.server.state(),
                            ServerState::External | ServerState::Unmanaged
                        ) {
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
            ControlCommand::Show => {
                self.show_tray();
                control::ok_response()
            }
            ControlCommand::Open => {
                match self.server.state() {
                    ServerState::Running | ServerState::External => self.open_now(),
                    ServerState::Unmanaged => {
                        if self.open_unmanaged_external() {
                            return control::ok_response();
                        }
                        self.server.mark_stopped();
                        self.request_open();
                        if let Err(error) = self.start_with_notice(false) {
                            self.cancel_open();
                            return control::error_response(&error);
                        }
                    }
                    _ => {
                        if self.open_unmanaged_external() {
                            return control::ok_response();
                        }
                        self.request_open();
                        if let Err(error) = self.start_with_notice(false) {
                            self.cancel_open();
                            return control::error_response(&error);
                        }
                    }
                }
                control::ok_response()
            }
            ControlCommand::Start => {
                if matches!(
                    self.server.state(),
                    ServerState::External | ServerState::Unmanaged
                ) {
                    return control::error_response(i18n::t(self.lang).read_only_error);
                }
                match self.start_with_notice(false) {
                    Ok(()) => control::ok_response(),
                    Err(error) => control::error_response(&error),
                }
            }
            ControlCommand::Stop => {
                if matches!(
                    self.server.state(),
                    ServerState::External | ServerState::Unmanaged
                ) {
                    return control::error_response(i18n::t(self.lang).read_only_error);
                }
                self.stop();
                control::ok_response()
            }
            ControlCommand::Restart => {
                if matches!(
                    self.server.state(),
                    ServerState::External | ServerState::Unmanaged
                ) {
                    return control::error_response(i18n::t(self.lang).read_only_error);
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
            ControlCommand::Reload => {
                let report = self.reload_config();
                control::reload_response(
                    report.error,
                    &report.warnings,
                    report.plan.service,
                    report.plan.identity,
                )
            }
            ControlCommand::Quit { keep_server: true } => {
                let state = self.server.state();
                if !state.is_active() {
                    return control::error_response("no running service to keep");
                }
                if !state.is_owned() {
                    // Nothing to keep alive and nothing to hide (D28); exiting
                    // is `quit`, which leaves the external service alone.
                    return control::error_response(i18n::t(self.lang).hide_unavailable);
                }
                self.hide_tray();
                control::ok_response()
            }
            ControlCommand::Quit { keep_server: false } => {
                // An external instance is not the tray's to stop (D9): only the
                // tray process goes away, and `exit_keep_service` does not call
                // `Server::stop()`.
                if self.server.state().is_owned() {
                    self.exit_and_stop();
                } else {
                    self.exit_keep_service();
                }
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
            Action::Reload => self.reload_config_with_notice(),
            Action::OpenConfig => self.open_config(),
            Action::OpenDshHome => self.open_dsh_home(),
            Action::UseVersion(index) => self.use_version(index),
            Action::CheckUpdate => self.check_update(),
            Action::InstallUpdate => self.install_update(),
            Action::About => self.about(),
            Action::QuitKeep => self.hide_tray(),
            Action::QuitDetach => self.exit_keep_service(),
            Action::QuitStop => self.exit_and_stop(),
        }
    }

    pub fn show_menu(&mut self, x: i32, y: i32) {
        menu::show(self, x, y);
    }

    pub fn re_add_icon(&mut self) {
        if self.hidden || self.icon.is_null() {
            return;
        }
        self.icon_registered = win::add_icon(self.hwnd, self.icon, &self.tooltip());
        if self.icon_registered {
            self.refresh_icon(true);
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
        match win::autostart::set(next, self.lang) {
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
        let _ = win::shell::open(&self.paths.log_dir().display().to_string());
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

    /// Re-read `tray.yml` and apply everything that does not need a new
    /// process. The menu adds the explanation; the control plane returns it.
    fn reload_config(&mut self) -> ReloadReport {
        let (next, warnings) = match crate::settings::read(&self.config_path) {
            Ok(loaded) => loaded,
            Err(error) => {
                return ReloadReport {
                    plan: ReloadPlan::default(),
                    warnings: Vec::new(),
                    error: Some(error),
                };
            }
        };
        let plan = plan_reload(&self.settings, &next);
        let next = if plan.identity {
            // A new home/profile would re-key the mutex, pipe and on-disk state
            // under a running process. Keep the old identity and say so.
            keep_identity(&self.settings, next)
        } else {
            next
        };
        self.settings = next;
        self.warnings = warnings;
        self.lang = i18n::detect(&self.settings.ui.locale);
        self.apply_theme();
        self.server.apply_reload(&self.settings, self.lang);
        self.dshvm = versions::Dshvm::discover(&self.settings);
        self.installed = versions::read_installed();
        self.update_tags = cached_update_tags(&self.settings);
        self.refresh_update_target();
        self.refresh_icon(true);
        // `dsh.allow_external` and `dsh.port` decide how a listener we do not
        // own is classified, so re-evaluate the current port right away.
        self.discover_external(false);
        ReloadReport {
            plan,
            warnings: self.warnings.clone(),
            error: None,
        }
    }

    fn reload_config_with_notice(&mut self) {
        let report = self.reload_config();
        let strings = i18n::t(self.lang);
        if let Some(error) = report.error {
            win::warning(&format!(
                "{}\n\n{}\n{error}",
                strings.reload_failed,
                self.config_path.display()
            ));
            return;
        }
        if report.warnings.is_empty() && !report.plan.service && !report.plan.identity {
            return;
        }
        let mut text = strings.reload_done.to_string();
        if report.plan.identity {
            text.push('\n');
            text.push_str(strings.reload_tray_restart);
        }
        if report.plan.service {
            text.push('\n');
            text.push_str(strings.reload_service_restart);
        }
        if !report.warnings.is_empty() {
            text.push_str("\n\n");
            text.push_str(strings.about_warnings);
            for warning in &report.warnings {
                text.push_str("\n· ");
                text.push_str(warning);
            }
        }
        win::about(self.hwnd, &text);
    }

    fn open_dsh_home(&mut self) {
        let home = target::home_or_default(&self.settings);
        let _ = win::shell::open(&home.display().to_string());
    }

    fn about(&mut self) {
        let strings = i18n::t(self.lang);
        let mut text = format!(
            "{}\n\n{} {}\n{} {}",
            strings.about_text,
            strings.about_version,
            env!("CARGO_PKG_VERSION"),
            strings.about_config,
            self.config_path.display()
        );
        if !self.warnings.is_empty() {
            text.push_str("\n\n");
            text.push_str(strings.about_warnings);
            for warning in &self.warnings {
                text.push_str("\n· ");
                text.push_str(warning);
            }
        }
        if self.server.state() == ServerState::Failed {
            let lines = self.server.last_lines();
            if !lines.is_empty() {
                text.push_str("\n\n");
                text.push_str(strings.about_recent_output);
                for line in lines.iter().rev().take(8).rev() {
                    text.push('\n');
                    text.push_str(line);
                }
            }
        }
        win::about(self.hwnd, &text);
    }

    /// Exit the tray without touching a service it does not own. Only valid in
    /// read-only states: closing a kill-on-close Job would take the service
    /// down with the tray, so an owned child must go through `exit_and_stop`.
    fn exit_keep_service(&mut self) {
        debug_assert!(
            !self.server.state().is_owned(),
            "exit_keep_service() with an owned service"
        );
        self.server.release_for_exit();
        unsafe { DestroyWindow(self.hwnd) };
    }

    /// Exit the tray and stop the service it owns. Never reached for an
    /// external instance: `Server::stop()` would terminate it (D9).
    fn exit_and_stop(&mut self) {
        if self.server.state().is_owned() {
            self.server.stop();
        }
        unsafe { DestroyWindow(self.hwnd) };
    }

    pub fn status_line(&self) -> String {
        let label = self.state_label();
        let version = self.server.version().unwrap_or(i18n::t(self.lang).unknown);
        // One short row: a failure's reason is not appended here, it is shown
        // on wrapped explanation rows under this line (see `failure_hint`).
        format!(
            "DSH · {label} · {} · {version} · :{}",
            self.server.profile(),
            self.server.port()
        )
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
            ServerState::Running | ServerState::External | ServerState::Unmanaged
        ) && !self.server.has_token()
        {
            text.push_str(" · ");
            text.push_str(i18n::t(self.lang).no_token);
        }
        // The reason is deliberately left out: the tooltip is one unwrapped
        // shell line, and the menu already explains the state on wrapped rows.
        text
    }

    fn state_label(&self) -> &'static str {
        let strings = i18n::t(self.lang);
        match self.server.state() {
            ServerState::Stopped => strings.state_stopped,
            ServerState::Starting => strings.state_starting,
            ServerState::Running => strings.state_running,
            ServerState::External => strings.state_external,
            ServerState::Unmanaged => strings.state_unmanaged,
            ServerState::Restarting => strings.state_restarting,
            ServerState::Failed => strings.state_failed,
        }
    }

    fn refresh_icon(&mut self, force: bool) {
        // The hint belongs to a failed attempt or an unmanaged instance; drop it
        // once the state moves on.
        if !matches!(
            self.server.state(),
            ServerState::Failed | ServerState::Unmanaged
        ) {
            self.failure_hint = None;
        }
        let state = match self.server.state() {
            ServerState::Stopped => IconState::Stopped,
            ServerState::Starting => IconState::Starting,
            ServerState::Running => IconState::Running,
            ServerState::External => IconState::External,
            ServerState::Unmanaged => IconState::Unmanaged,
            ServerState::Restarting => IconState::Restarting,
            ServerState::Failed => IconState::Failed,
        };
        let has_token = self.server.has_token();
        if !self.hidden && (force || self.icon_state != Some((state, has_token))) {
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
            let icon = icon::create(state, has_token, size);
            if !icon.is_null() {
                icon::destroy(self.icon);
                self.icon = icon;
                self.icon_state = Some((state, has_token));
            }
        }
        if !self.hidden && self.icon_registered && !self.icon.is_null() {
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

    #[test]
    fn opening_waits_only_for_a_freshly_ready_service_without_a_token() {
        let now = Instant::now();
        let fresh = Some(now);
        let at_grace = now
            .checked_sub(OPEN_TOKEN_GRACE)
            .expect("instant arithmetic");
        let older = now
            .checked_sub(OPEN_TOKEN_GRACE * 2)
            .expect("instant arithmetic");

        // Port up, token line still in flight: hold the browser back.
        assert!(opening_waits_for_token(false, fresh, now));
        // The token arrived: open immediately.
        assert!(!opening_waits_for_token(true, fresh, now));
        // Ready for the whole grace, still no token: do not wait.
        assert!(!opening_waits_for_token(false, Some(at_grace), now));
        assert!(!opening_waits_for_token(false, Some(older), now));
        // No readiness observed yet (defensive): do not wait.
        assert!(!opening_waits_for_token(false, None, now));
    }

    #[test]
    fn the_instance_key_is_stable_and_profile_scoped() {
        let settings = Settings::default();
        let key = instance_key(&settings);
        assert_eq!(key, instance_key(&settings.clone()));
        let mut other = settings.clone();
        other.dsh.profile = "tui".to_string();
        assert_ne!(key, instance_key(&other));
    }

    #[test]
    fn a_reload_reports_only_what_needs_a_later_start() {
        let current = Settings::default();

        let mut live = current.clone();
        live.ui.locale = "zh".to_string();
        live.logs.max_bytes = 1_048_576;
        live.update.registry = "https://registry.npmmirror.com".to_string();
        assert_eq!(plan_reload(&current, &live), ReloadPlan::default());

        let mut launch = current.clone();
        launch.dsh.port = 3091;
        assert_eq!(
            plan_reload(&current, &launch),
            ReloadPlan {
                service: true,
                identity: false,
            }
        );

        let mut profile = current.clone();
        profile.dsh.profile = "tui".to_string();
        let plan = plan_reload(&current, &profile);
        assert!(plan.identity && !plan.service);

        let mut home = current.clone();
        home.dsh.home = r"C:\dsh-alt".to_string();
        assert!(plan_reload(&current, &home).identity);
    }

    #[test]
    fn a_reload_keeps_the_running_instance_identity() {
        let current = Settings::default();
        let mut next = current.clone();
        next.dsh.profile = "tui".to_string();
        next.dsh.home = r"C:\dsh-alt".to_string();
        next.ui.locale = "zh".to_string();

        let next = keep_identity(&current, next);
        assert_eq!(next.dsh.profile, current.dsh.profile);
        assert_eq!(next.dsh.home, current.dsh.home);
        assert_eq!(next.ui.locale, "zh");
    }
}
