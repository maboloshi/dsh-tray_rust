//! Ownership of the dsh child process: Job Object, output pipes, log rotation
//! and capture of the authenticated URL printed at startup.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

use crate::dsh::target;
use crate::dsh::token;
use crate::i18n::{self, Lang};
use crate::paths::InstancePaths;
use crate::settings::{RestartPolicy, Settings};
use crate::state::ServerState;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_LINES: usize = 40;
const PORT_LOST_GRACE_TICKS: u8 = 3;
const SYNCHRONIZE: u32 = 0x0010_0000;

struct AdoptedProcess {
    handle: HANDLE,
}

impl AdoptedProcess {
    /// `Some(code)` once the process has exited, `None` while it is alive.
    fn exit_code(&self) -> Option<u32> {
        unsafe {
            match WaitForSingleObject(self.handle, 0) {
                WAIT_TIMEOUT => None,
                WAIT_OBJECT_0 => {
                    let mut code = 0u32;
                    (GetExitCodeProcess(self.handle, &mut code) != 0).then_some(code)
                }
                _ => None,
            }
        }
    }
}

/// One rotating log sink shared by the stdout and stderr readers.
struct LogSink {
    path: PathBuf,
    file: Option<File>,
    max_bytes: u64,
    keep: u32,
    written: u64,
}

impl LogSink {
    fn open(path: PathBuf, max_bytes: u64, keep: u32) -> Option<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        if std::fs::metadata(&path)
            .map(|meta| meta.len() >= max_bytes)
            .unwrap_or(false)
        {
            rotate(&path, keep);
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok()?;
        let written = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        Some(Self {
            path,
            file: Some(file),
            max_bytes,
            keep,
            written,
        })
    }

    fn write_line(&mut self, line: &str) {
        if self.file.is_none() {
            return;
        }
        let needed = line.len() as u64 + 1;
        if self.written > 0 && self.written.saturating_add(needed) > self.max_bytes {
            self.rotate();
        }
        if let Some(file) = self.file.as_mut() {
            if writeln!(file, "{line}").is_ok() {
                self.written = self.written.saturating_add(needed);
            }
        }
    }

    fn rotate(&mut self) {
        self.file = None;
        rotate(&self.path, self.keep);
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.written = 0;
    }
}

pub struct Server {
    child: Option<Child>,
    adopted: Option<AdoptedProcess>,
    job: HANDLE,
    pid: Option<u32>,
    created: Option<u64>,
    port: u16,
    profile: String,
    version: Option<String>,
    token: Arc<Mutex<Option<String>>>,
    lines: Arc<Mutex<VecDeque<String>>>,
    /// Shared with the stdout/stderr readers so log rotation follows a reload.
    log: Option<Arc<Mutex<LogSink>>>,
    paths: InstancePaths,
    lang: Lang,
    log_path: PathBuf,
    started_at: Option<Instant>,
    deadline: Option<Instant>,
    state: ServerState,
    stop_requested: bool,
    cache_attempted: bool,
    restart_policy: RestartPolicy,
    restart_window: Duration,
    restart_deadline: Option<Instant>,
    restart_requested: bool,
    restart_after_window: bool,
    port_lost_ticks: u8,
    last_error: Option<String>,
}

impl Server {
    /// The state before anything has been started.
    pub fn stopped(settings: &Settings, paths: InstancePaths, lang: Lang) -> Self {
        Self {
            child: None,
            adopted: None,
            job: std::ptr::null_mut(),
            pid: None,
            created: None,
            port: settings.dsh.port,
            profile: target::profile(settings),
            version: None,
            token: Arc::new(Mutex::new(None)),
            lines: Arc::new(Mutex::new(VecDeque::new())),
            log: None,
            log_path: paths.server_log(),
            paths,
            lang,
            started_at: None,
            deadline: None,
            state: ServerState::Stopped,
            stop_requested: false,
            cache_attempted: false,
            restart_policy: settings.restart.on_exit,
            restart_window: Duration::from_millis(settings.restart.window_ms),
            restart_deadline: None,
            restart_requested: false,
            restart_after_window: false,
            port_lost_ticks: 0,
            last_error: None,
        }
    }

    /// Spawn `node <bin.js> --profile <profile> --no-open --port <port>`.
    pub fn start(settings: &Settings, paths: InstancePaths, lang: Lang) -> Result<Self, String> {
        Self::start_at(settings, settings.dsh.port, paths, lang)
    }

    /// Start at a preferred port, falling forward when it is already taken.
    pub fn start_at(
        settings: &Settings,
        preferred_port: u16,
        paths: InstancePaths,
        lang: Lang,
    ) -> Result<Self, String> {
        let target = target::resolve(settings, lang)?;
        let port = pick_port(preferred_port).ok_or_else(|| {
            i18n::t(lang)
                .err_no_free_port
                .replace("{port}", &preferred_port.to_string())
        })?;
        let log_path = paths.server_log();
        let log = LogSink::open(
            log_path.clone(),
            settings.logs.max_bytes,
            settings.logs.keep,
        )
        .map(|sink| Arc::new(Mutex::new(sink)));
        let job = create_job(lang)?;

        let mut command = Command::new(&target.node);
        command
            .arg(&target.bin)
            .arg("--profile")
            .arg(&target.profile)
            .arg("--no-open")
            .arg("--port")
            .arg(port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        for argument in &settings.dsh.args {
            command.arg(argument);
        }
        if let Some(home) = &target.home {
            command.env("DSH_HOME", home);
        }

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                unsafe { CloseHandle(job) };
                return Err(i18n::t(lang)
                    .err_spawn_failed
                    .replace("{node}", &target.node)
                    .replace("{error}", &error.to_string()));
            }
        };
        let pid = child.id();
        let created = crate::dsh::discover::process_created(pid);
        token::clear(&paths.session());

        // Nested jobs are supported on Windows 8+, but a process may already be in
        // a job that forbids nesting; failing here only costs the kill-on-close
        // guarantee, so keep going and fall back to killing the child directly.
        let assigned = unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) != 0 };
        let job = if assigned {
            job
        } else {
            unsafe { CloseHandle(job) };
            std::ptr::null_mut()
        };

        let token = Arc::new(Mutex::new(None));
        let lines = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(stdout) = child.stdout.take() {
            spawn_reader(stdout, log.clone(), Some(token.clone()), lines.clone());
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_reader(stderr, log.clone(), None, lines.clone());
        }

        if let Some(sink) = &log {
            if let Ok(mut sink) = sink.lock() {
                sink.write_line(&format!(
                    "=== dsh {} started: pid {} port {} ===",
                    target.profile,
                    child.id(),
                    port
                ));
            }
        }

        Ok(Self {
            child: Some(child),
            adopted: None,
            job,
            pid: Some(pid),
            created,
            port,
            profile: target.profile,
            version: target.version,
            token,
            lines,
            log: log.clone(),
            paths,
            lang,
            log_path,
            started_at: Some(Instant::now()),
            deadline: Some(Instant::now() + Duration::from_millis(settings.dsh.start_timeout_ms)),
            state: ServerState::Starting,
            stop_requested: false,
            cache_attempted: false,
            restart_policy: settings.restart.on_exit,
            restart_window: Duration::from_millis(settings.restart.window_ms),
            restart_deadline: None,
            restart_requested: false,
            restart_after_window: false,
            port_lost_ticks: 0,
            last_error: None,
        })
    }

    /// Physical liveness and readiness, collapsed into one state transition.
    pub fn poll(&mut self) {
        if let Some(code) = self.poll_process_exit() {
            self.handle_exit(code);
            return;
        }

        if self.child.is_some() || self.adopted.is_some() {
            self.poll_live();
            return;
        }

        match self.state {
            ServerState::Restarting => self.poll_restart(),
            ServerState::External if !port_open(self.port) => self.mark_stopped(),
            _ => {}
        }
    }

    fn poll_process_exit(&mut self) -> Option<Option<i32>> {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.child = None;
                    return Some(status.code());
                }
                Ok(None) => {}
                Err(_) => {}
            }
        }
        if let Some(adopted) = self.adopted.as_ref() {
            if let Some(code) = adopted.exit_code() {
                self.close_adopted();
                return Some(Some(code as i32));
            }
        }
        None
    }

    fn poll_live(&mut self) {
        if self.state == ServerState::Starting {
            if self.token_url().is_some() || port_open(self.port) {
                self.state = ServerState::Running;
                self.port_lost_ticks = 0;
            } else if self
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                self.stop();
                self.state = ServerState::Failed;
                self.last_error = Some(i18n::t(self.lang).err_start_timeout.to_string());
                return;
            } else {
                return;
            }
        }

        if self.state != ServerState::Running {
            return;
        }
        if port_open(self.port) {
            self.port_lost_ticks = 0;
            self.cache_token();
        } else {
            self.port_lost_ticks = self.port_lost_ticks.saturating_add(1);
            if self.port_lost_ticks >= PORT_LOST_GRACE_TICKS {
                let reason = i18n::t(self.lang).err_port_lost.to_string();
                self.force_restart(&reason);
            }
        }
    }

    fn handle_exit(&mut self, code: Option<i32>) {
        self.close_adopted();
        self.pid = None;
        self.created = None;
        self.started_at = None;
        self.port_lost_ticks = 0;
        self.cache_attempted = false;
        token::clear(&self.paths.session());
        if let Ok(mut token) = self.token.lock() {
            *token = None;
        }

        if self.stop_requested {
            self.cleanup_job();
            self.state = ServerState::Stopped;
            self.stop_requested = false;
            self.restart_deadline = None;
            return;
        }

        let strings = i18n::t(self.lang);
        let reason = match code {
            Some(code) => format!(
                "{}{}",
                strings.err_exited,
                strings.err_exit_code.replace("{code}", &code.to_string())
            ),
            None => strings.err_exited.to_string(),
        };
        match self.restart_policy {
            RestartPolicy::Never => {
                self.cleanup_job();
                if code == Some(0) {
                    self.state = ServerState::Stopped;
                    self.last_error = None;
                } else {
                    self.state = ServerState::Failed;
                    self.last_error = Some(reason);
                }
            }
            RestartPolicy::OnCrash | RestartPolicy::Always => {
                // Keep the job open during the restart window: a self-restarting
                // dsh may already have spawned its replacement into it, and any
                // leftover descendants must be killed if no replacement appears.
                self.begin_restart(reason, code);
            }
        }
    }

    fn begin_restart(&mut self, reason: String, code: Option<i32>) {
        self.state = ServerState::Restarting;
        self.last_error = Some(reason);
        self.restart_deadline = Some(Instant::now() + self.restart_window);
        self.restart_after_window = match self.restart_policy {
            RestartPolicy::Always => true,
            RestartPolicy::OnCrash => code != Some(0),
            RestartPolicy::Never => false,
        };
        self.restart_requested = false;
    }

    fn force_restart(&mut self, reason: &str) {
        self.stop();
        if self.restart_policy == RestartPolicy::Never {
            self.state = ServerState::Failed;
            self.last_error = Some(reason.to_string());
            return;
        }
        self.begin_restart(reason.to_string(), None);
    }

    fn poll_restart(&mut self) {
        if port_open(self.port) {
            if let Some(instance) = crate::dsh::discover::match_listener(&self.profile, self.port) {
                let version = self.version.clone();
                if self.adopt(&instance, None, version) {
                    return;
                }
                // We cannot take it over. Drop the old job (and anything it
                // still holds) so an "external" label never owns processes.
                self.cleanup_job();
                self.mark_external(&instance, None);
                return;
            }
        }

        if self
            .restart_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.restart_deadline = None;
            // The window is over. Kill whatever the old job still holds: if a
            // replacement had appeared it would have been adopted above.
            self.cleanup_job();
            if self.restart_after_window {
                self.state = ServerState::Failed;
                self.restart_requested = true;
                self.last_error = Some(i18n::t(self.lang).err_restart_window.to_string());
            } else {
                self.state = ServerState::Stopped;
                self.restart_requested = false;
                self.last_error = None;
            }
        }
    }

    /// Take over the replacement a self-restarting service spawned. The old job
    /// is kept: the replacement usually already belongs to it, and the job is
    /// still the only way to reap leftover descendants if no replacement shows.
    pub fn adopt(
        &mut self,
        instance: &crate::dsh::discover::DshInstance,
        token: Option<String>,
        version: Option<String>,
    ) -> bool {
        if let (Some(expected), Some(actual)) = (
            instance.created,
            crate::dsh::discover::process_created(instance.pid),
        ) {
            if expected != actual {
                return false;
            }
        }
        unsafe {
            let handle = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION
                    | PROCESS_SET_QUOTA
                    | PROCESS_TERMINATE
                    | SYNCHRONIZE,
                0,
                instance.pid,
            );
            if handle.is_null() {
                return false;
            }
            if self.job.is_null() {
                let job = create_job(self.lang).unwrap_or(std::ptr::null_mut());
                if !job.is_null() && AssignProcessToJobObject(job, handle) == 0 {
                    CloseHandle(job);
                } else {
                    self.job = job;
                }
            } else {
                // Already-in-job assignment is idempotent on Windows 8+;
                // failing here still leaves the adopted handle killable by
                // `stop()` as a fallback.
                let _ = AssignProcessToJobObject(self.job, handle);
            }
            self.adopted = Some(AdoptedProcess { handle });
        }

        self.port = instance.port;
        self.pid = Some(instance.pid);
        self.created = instance.created;
        self.version = version;
        self.state = ServerState::Running;
        self.started_at = Some(Instant::now());
        self.deadline = None;
        self.restart_deadline = None;
        self.restart_requested = false;
        self.restart_after_window = false;
        self.port_lost_ticks = 0;
        self.cache_attempted = false;
        self.last_error = None;
        if let Ok(mut slot) = self.token.lock() {
            *slot = token;
        }
        true
    }

    fn close_adopted(&mut self) {
        if let Some(adopted) = self.adopted.take() {
            unsafe { CloseHandle(adopted.handle) };
        }
    }

    /// Withdraw a pending automatic restart after the loop guard gives up.
    pub fn take_restart_request(&mut self) -> bool {
        std::mem::take(&mut self.restart_requested)
    }

    fn cache_token(&mut self) {
        if self.cache_attempted {
            return;
        }
        let Some(url) = self.token_url() else {
            return;
        };
        let (Some(pid), Some(created)) = (self.pid, self.created) else {
            self.cache_attempted = true;
            return;
        };
        self.cache_attempted = true;
        let _ = token::save(&self.paths.session(), pid, created, self.port, &url);
    }

    pub fn stop(&mut self) {
        self.stop_requested = true;
        self.restart_deadline = None;
        self.restart_requested = false;
        self.restart_after_window = false;
        if let Some(mut child) = self.child.take() {
            if !self.job.is_null() {
                unsafe { TerminateJobObject(self.job, 1) };
            }
            // Also ask the direct child to die: if the job assignment failed,
            // or TerminateJobObject could not run, this is the fallback.
            let _ = child.kill();
            if !wait_child(&mut child, Duration::from_secs(5)) {
                // Leave the handle with the OS; never block the UI thread
                // forever on a process that refuses to die.
            }
        }
        if let Some(adopted) = self.adopted.take() {
            if !self.job.is_null() {
                unsafe { TerminateJobObject(self.job, 1) };
            } else {
                unsafe { TerminateProcess(adopted.handle, 1) };
            }
            unsafe {
                if WaitForSingleObject(adopted.handle, 2_000) == WAIT_TIMEOUT {
                    TerminateProcess(adopted.handle, 1);
                    let _ = WaitForSingleObject(adopted.handle, 2_000);
                }
                CloseHandle(adopted.handle);
            }
        }
        self.cleanup_job();
        if let Ok(mut token) = self.token.lock() {
            *token = None;
        }
        token::clear(&self.paths.session());
        self.pid = None;
        self.created = None;
        self.cache_attempted = false;
        self.port_lost_ticks = 0;
        self.started_at = None;
        self.state = ServerState::Stopped;
        self.stop_requested = false;
        // The readers are gone with the child; a reloaded log size is picked up
        // by the next `start_at`.
        self.log = None;
    }

    /// Apply the settings that can change without respawning: restart policy,
    /// restart window, log rotation and the language of later error strings.
    /// Launch-only settings (`dsh.command`, `node`, `port`, `args`, timeout) are
    /// read again by [`Self::start_at`]; `home`/`profile` never change in place
    /// because they name this instance.
    pub fn apply_reload(&mut self, settings: &Settings, lang: Lang) {
        self.restart_policy = settings.restart.on_exit;
        self.restart_window = Duration::from_millis(settings.restart.window_ms);
        self.lang = lang;
        if let Some(log) = &self.log {
            if let Ok(mut sink) = log.lock() {
                sink.max_bytes = settings.logs.max_bytes;
                sink.keep = settings.logs.keep;
            }
        }
        if !self.state.is_active() {
            // Nothing owns the old port/profile, so the menu and the next
            // discovery round should already show the reloaded ones.
            self.port = settings.dsh.port;
            self.profile = target::profile(settings);
        }
    }

    /// Let go of everything the tray holds on a service it does not own, without
    /// terminating it. Only for read-only states: the Job is kill-on-close, so
    /// a live Job is stripped of that limit before the handle is closed instead
    /// of taking the service down with the tray (D28).
    pub fn release_for_exit(&mut self) {
        self.close_adopted();
        if !self.job.is_null() {
            unsafe {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = 0;
                SetInformationJobObject(
                    self.job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                CloseHandle(self.job);
            }
            self.job = std::ptr::null_mut();
        }
    }

    pub fn mark_external(
        &mut self,
        instance: &crate::dsh::discover::DshInstance,
        cached_url: Option<String>,
    ) {
        self.port = instance.port;
        self.pid = Some(instance.pid);
        self.created = instance.created;
        self.version = None;
        self.state = ServerState::External;
        self.started_at = None;
        self.last_error = None;
        self.cache_attempted = true;
        self.restart_deadline = None;
        self.restart_requested = false;
        self.restart_after_window = false;
        self.port_lost_ticks = 0;
        if let Ok(mut token) = self.token.lock() {
            *token = cached_url;
        }
    }

    /// Record a dsh on the port that the tray deliberately does not manage
    /// (`dsh.allow_external` off). It is healthy, not a failed start.
    pub fn mark_unmanaged(&mut self, instance: &crate::dsh::discover::DshInstance, reason: String) {
        self.cleanup_job();
        self.port = instance.port;
        self.pid = Some(instance.pid);
        self.created = instance.created;
        self.version = None;
        self.state = ServerState::Unmanaged;
        self.started_at = None;
        self.last_error = Some(reason);
        self.cache_attempted = true;
        self.restart_deadline = None;
        self.restart_requested = false;
        self.restart_after_window = false;
        self.port_lost_ticks = 0;
        if let Ok(mut token) = self.token.lock() {
            *token = None;
        }
    }

    /// Fill the live token found outside stdout (bridge or DPAPI cache).
    pub fn set_token(&mut self, url: Option<String>) {
        if let Some(url) = url {
            if let Ok(mut slot) = self.token.lock() {
                *slot = Some(url);
            }
        }
    }

    /// Record a start-time failure (for example, the port belongs to another
    /// program) without pretending the tray owns a child.
    pub fn mark_failed(&mut self, reason: String) {
        self.state = ServerState::Failed;
        self.version = None;
        self.started_at = None;
        self.last_error = Some(reason);
        self.restart_deadline = None;
        self.restart_requested = false;
        self.restart_after_window = false;
        self.port_lost_ticks = 0;
        self.cleanup_job();
        if let Ok(mut token) = self.token.lock() {
            *token = None;
        }
        token::clear(&self.paths.session());
    }

    /// Return to Stopped after an external instance or port conflict disappears.
    pub fn mark_stopped(&mut self) {
        self.state = ServerState::Stopped;
        self.version = None;
        self.started_at = None;
        self.last_error = None;
        self.pid = None;
        self.created = None;
        self.cache_attempted = false;
        self.restart_deadline = None;
        self.restart_requested = false;
        self.restart_after_window = false;
        self.port_lost_ticks = 0;
        self.cleanup_job();
        if let Ok(mut token) = self.token.lock() {
            *token = None;
        }
        token::clear(&self.paths.session());
    }

    fn cleanup_job(&mut self) {
        if !self.job.is_null() {
            unsafe {
                TerminateJobObject(self.job, 1);
                CloseHandle(self.job);
            }
            self.job = std::ptr::null_mut();
        }
    }

    pub fn state(&self) -> ServerState {
        self.state
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Process creation time, the other half of "this is the same process".
    pub fn created(&self) -> Option<u64> {
        self.created
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub fn has_token(&self) -> bool {
        self.token
            .lock()
            .map(|token| token.is_some())
            .unwrap_or(false)
    }

    pub fn token_url(&self) -> Option<String> {
        self.token.lock().ok().and_then(|token| token.clone())
    }

    /// The authenticated URL when available, otherwise the clean origin.
    pub fn url(&self) -> String {
        self.token_url()
            .unwrap_or_else(|| format!("http://127.0.0.1:{}", self.port))
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at
            .map(|at| at.elapsed().as_secs())
            .unwrap_or(0)
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn last_lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Normally the job close below already killed it; this covers the
            // "job assignment failed" fallback.
            let _ = child.kill();
            let _ = child.try_wait();
        }
        if let Some(adopted) = self.adopted.take() {
            if self.job.is_null() {
                token::clear(&self.paths.session());
                unsafe {
                    TerminateProcess(adopted.handle, 1);
                }
            }
            unsafe { CloseHandle(adopted.handle) };
        }
        if !self.job.is_null() {
            // Closing a kill-on-close job also ends the service, so its cached
            // token can never be valid again.
            token::clear(&self.paths.session());
            unsafe { CloseHandle(self.job) };
            self.job = std::ptr::null_mut();
        }
    }
}

fn create_job(lang: Lang) -> Result<HANDLE, String> {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(i18n::t(lang).err_job_create.to_string());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            CloseHandle(job);
            return Err(i18n::t(lang).err_job_config.to_string());
        }
        Ok(job)
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    reader: R,
    log: Option<Arc<Mutex<LogSink>>>,
    token: Option<Arc<Mutex<Option<String>>>>,
    lines: Arc<Mutex<VecDeque<String>>>,
) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let text = line.trim_end_matches(['\r', '\n']).to_string();
                    let logged = redact_line(&text);
                    if let Some(sink) = &log {
                        if let Ok(mut sink) = sink.lock() {
                            sink.write_line(&logged);
                        }
                    }
                    if let Some(token) = &token {
                        if let Ok(mut slot) = token.lock() {
                            if slot.is_none() {
                                if let Some(url) = parse_url_line(&text) {
                                    *slot = Some(url);
                                }
                            }
                        }
                    }
                    if let Ok(mut lines) = lines.lock() {
                        if lines.len() >= MAX_LINES {
                            lines.pop_front();
                        }
                        // Keep the ring bounded even for a pathological line.
                        lines.push_back(logged.chars().take(2000).collect());
                    }
                }
                Err(_) => break,
            }
        }
    });
}

/// Poll a child for a bounded time. Never let a stuck Terminate call freeze the
/// UI thread forever.
fn wait_child(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return true,
        }
    }
}

/// Extract the authenticated URL from `dsh web: <url>`.
pub fn parse_url_line(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("dsh web:")?;
    let url = rest.trim();
    if url.starts_with("http://") || url.starts_with("https://") {
        Some(url.to_string())
    } else {
        None
    }
}

/// The token-bearing URL may be parsed in memory but never logged or shown.
pub fn redact_line(line: &str) -> String {
    if let Some(url) = parse_url_line(line) {
        return line.replacen(&url, "<redacted>", 1);
    }

    // Defensive fallback for a URL printed outside the documented prefix.
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(index) = next_url_start(rest) {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        let end = tail
            .find(|ch: char| ch.is_whitespace())
            .unwrap_or(tail.len());
        let candidate = &tail[..end];
        if candidate.contains("token=") {
            out.push_str("<redacted>");
        } else {
            out.push_str(candidate);
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn next_url_start(value: &str) -> Option<usize> {
    match (value.find("http://"), value.find("https://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// First port at or after `start` that accepts a loopback bind.
pub fn pick_port(start: u16) -> Option<u16> {
    let end = start.saturating_add(99);
    for port in start..=end {
        if port == 0 {
            continue;
        }
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Some(port);
        }
    }
    None
}

pub fn port_open(port: u16) -> bool {
    TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}")
            .parse()
            .expect("loopback address is valid"),
        Duration::from_millis(150),
    )
    .is_ok()
}

fn rotate(path: &Path, keep: u32) {
    for index in (1..keep).rev() {
        let from = sibling(path, index);
        let to = sibling(path, index + 1);
        if from.exists() {
            let _ = std::fs::rename(from, to);
        }
    }
    let _ = std::fs::rename(path, sibling(path, 1));
}

fn sibling(path: &Path, index: u32) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::InstancePaths;

    fn test_server() -> Server {
        Server::stopped(
            &Settings::default(),
            InstancePaths::new(9),
            crate::i18n::Lang::Zh,
        )
    }

    #[test]
    fn parses_only_the_authenticated_line() {
        assert_eq!(
            parse_url_line("dsh web: http://127.0.0.1:3080/?token=abc").as_deref(),
            Some("http://127.0.0.1:3080/?token=abc")
        );
        assert_eq!(parse_url_line("dsh web: opening the browser"), None);
        assert_eq!(parse_url_line("noise"), None);
    }

    #[test]
    fn never_logs_the_authenticated_url() {
        assert_eq!(
            redact_line("dsh web: http://127.0.0.1:3080/?token=secret"),
            "dsh web: <redacted>"
        );
        assert_eq!(
            redact_line("unexpected http://127.0.0.1:3080/?token=secret here"),
            "unexpected <redacted> here"
        );
        assert_eq!(
            redact_line("see https://example.com/docs for details"),
            "see https://example.com/docs for details"
        );
        assert_eq!(
            redact_line("dsh web: opening the browser"),
            "dsh web: opening the browser"
        );
        assert_eq!(redact_line("plain output"), "plain output");
    }

    #[test]
    fn a_clean_exit_waits_for_a_replacement_without_respawning() {
        let mut server = test_server();
        server.restart_policy = RestartPolicy::OnCrash;
        server.begin_restart("clean".to_string(), Some(0));
        assert_eq!(server.state, ServerState::Restarting);
        assert!(!server.restart_after_window);

        server.begin_restart("crash".to_string(), Some(1));
        assert!(server.restart_after_window);

        server.restart_policy = RestartPolicy::Always;
        server.begin_restart("clean".to_string(), Some(0));
        assert!(server.restart_after_window);

        server.restart_policy = RestartPolicy::Never;
        server.begin_restart("crash".to_string(), Some(1));
        assert!(!server.restart_after_window);
    }

    #[test]
    fn port_picker_skips_a_bound_port() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let busy = listener.local_addr().expect("addr").port();
        let picked = pick_port(busy).expect("a free port");
        assert_ne!(picked, busy);
        assert!(picked > busy);
    }

    #[test]
    fn the_log_rotates_while_the_service_is_running() {
        let dir = std::env::temp_dir().join("dsh-tray-log-sink-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("server.log");
        let mut sink = LogSink::open(path.clone(), 32, 3).expect("log sink");
        for _ in 0..8 {
            sink.write_line("0123456789");
        }
        assert!(path.exists(), "active log must be recreated");
        assert!(sibling(&path, 1).exists(), "rotated log must exist");
        drop(sink);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
