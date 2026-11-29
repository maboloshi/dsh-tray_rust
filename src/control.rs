//! Local control plane: a current-user-only named pipe with JSON Lines.
//!
//! The tray serves one request at a time and executes commands on the UI
//! thread. The CLI attaches to the console so a GUI-subsystem binary can still
//! print status without ever opening a window.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::ptr;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HWND,
    LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::app::App;
use crate::settings::Settings;
use crate::win;

const REQUEST_LIMIT: usize = 4096;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);
/// A client that connects and never sends a request must not wedge the tray.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const READ_POLL: Duration = Duration::from_millis(10);

/// SDDL: protected DACL, full access for the object owner only.
const SDDL: &str = "D:P(A;;GA;;;OW)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Open,
    Start,
    Stop,
    Restart,
    Reload,
    Show,
    Quit { keep_server: bool },
}

pub struct Request {
    pub command: Command,
    pub reply: Sender<String>,
}

pub struct ControlServer {
    receiver: Receiver<Request>,
}

impl ControlServer {
    pub fn start(hwnd: HWND, settings: &Settings) -> Result<Self, String> {
        let name = pipe_name(settings);
        let pipe = create_pipe(&name).ok_or_else(|| "cannot create control pipe".to_string())?;
        let pipe = pipe as isize;
        let hwnd = hwnd as isize;
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("dsh-tray-control".to_string())
            .spawn(move || serve(pipe, hwnd, sender))
            .map_err(|_| "cannot start control thread".to_string())?;
        Ok(Self { receiver })
    }

    pub fn try_recv(&self) -> Result<Request, TryRecvError> {
        self.receiver.try_recv()
    }
}

pub fn pipe_name(settings: &Settings) -> String {
    format!(
        r"\\.\pipe\dsh-tray-v1-{:016x}",
        crate::app::instance_key(settings)
    )
}

/// `None` for the tray, `Some(exit code)` for a CLI invocation.
pub fn run_cli(settings: &Settings, args: &[String]) -> Option<i32> {
    win::attach_console();
    let Some((command, json_output)) = parse_cli(args) else {
        usage();
        return Some(2);
    };

    let mut request = json!({"v": 1, "cmd": command_name(command)});
    if let Command::Quit { keep_server } = command {
        request["keep_server"] = json!(keep_server);
    }
    let request = format!("{request}\n");

    let mut file = match connect(&pipe_name(settings)) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("dsh-tray: {error}");
            return Some(2);
        }
    };
    if let Err(error) = file
        .write_all(request.as_bytes())
        .and_then(|_| file.flush())
    {
        eprintln!("dsh-tray: cannot send request: {error}");
        return Some(4);
    }

    let mut line = String::new();
    let mut reader = BufReader::new(file);
    if let Err(error) = reader.read_line(&mut line) {
        eprintln!("dsh-tray: cannot read response: {error}");
        return Some(4);
    }
    let line = line.trim();
    if line.is_empty() {
        eprintln!("dsh-tray: empty response");
        return Some(4);
    }
    let response: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(_) => {
            eprintln!("dsh-tray: malformed response");
            return Some(4);
        }
    };
    if let Some(false) = response.get("ok").and_then(Value::as_bool) {
        let message = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("command failed");
        eprintln!("dsh-tray: {message}");
        return Some(3);
    }

    if command == Command::Status {
        if json_output {
            println!("{line}");
        } else {
            print_status(&response);
        }
    } else {
        if command == Command::Reload {
            for warning in response
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                eprintln!("warning: {warning}");
            }
            if response.get("tray_restart").and_then(Value::as_bool) == Some(true) {
                eprintln!("dsh-tray: restart the tray to apply dsh.home / dsh.profile");
            } else if response.get("service_restart").and_then(Value::as_bool) == Some(true) {
                eprintln!("dsh-tray: new dsh launch settings apply on the next start or restart");
            }
        }
        println!("ok");
    }
    Some(0)
}

/// Ask the already-running tray to re-add its icon. Used when a second launch
/// finds the single-instance mutex held instead of exiting silently.
pub fn show_existing(settings: &Settings) -> bool {
    let Ok(mut file) = connect(&pipe_name(settings)) else {
        return false;
    };
    if file
        .write_all(b"{\"v\":1,\"cmd\":\"show\"}\n")
        .and_then(|_| file.flush())
        .is_err()
    {
        return false;
    }
    // Do not wait for the reply: a busy UI must not make a second launch hang.
    true
}

fn parse_cli(args: &[String]) -> Option<(Command, bool)> {
    let (name, rest) = args.split_first()?;
    let command = match name.as_str() {
        "status" => {
            let json_output = match rest {
                [] => false,
                [flag] if flag == "--json" => true,
                _ => return None,
            };
            return Some((Command::Status, json_output));
        }
        "open" if rest.is_empty() => Command::Open,
        "start" if rest.is_empty() => Command::Start,
        "stop" if rest.is_empty() => Command::Stop,
        "restart" if rest.is_empty() => Command::Restart,
        "reload" if rest.is_empty() => Command::Reload,
        "show" if rest.is_empty() => Command::Show,
        "hide" if rest.is_empty() => Command::Quit { keep_server: true },
        "quit" => match rest {
            [] => Command::Quit { keep_server: false },
            [flag] if flag == "--keep-server" => Command::Quit { keep_server: true },
            _ => return None,
        },
        _ => return None,
    };
    Some((command, false))
}

fn command_name(command: Command) -> &'static str {
    match command {
        Command::Status => "status",
        Command::Open => "open",
        Command::Start => "start",
        Command::Stop => "stop",
        Command::Restart => "restart",
        Command::Reload => "reload",
        Command::Show => "show",
        Command::Quit { .. } => "quit",
    }
}

fn usage() {
    eprintln!(
        "usage: dsh-tray.exe [status [--json] | open | start | stop | restart | reload | show | hide | quit [--keep-server]]"
    );
}

fn print_status(response: &Value) {
    let state = response.get("state").and_then(Value::as_str).unwrap_or("?");
    let port = response.get("port").and_then(Value::as_u64).unwrap_or(0);
    let version = response
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("-");
    let token = response
        .get("has_token")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    println!("state={state} port={port} version={version} token={token}");
}

fn connect(name: &str) -> Result<std::fs::File, String> {
    let mut last = None;
    for _ in 0..20 {
        match OpenOptions::new().read(true).write(true).open(name) {
            Ok(file) => return Ok(file),
            Err(error) => {
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) {
                    last = Some(error);
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                return Err(format!(
                    "no running tray for this DSH home/profile ({error})"
                ));
            }
        }
    }
    Err(format!(
        "control pipe is busy: {}",
        last.map(|error| error.to_string())
            .unwrap_or_else(|| "timeout".to_string())
    ))
}

fn serve(pipe: isize, hwnd: isize, sender: Sender<Request>) {
    let pipe = pipe as HANDLE;
    loop {
        if !accept(pipe) {
            unsafe { CloseHandle(pipe) };
            break;
        }
        let Some(command) = read_line(pipe).as_deref().and_then(parse_request) else {
            let _ = write_line(pipe, &error_response("invalid request"));
            unsafe { DisconnectNamedPipe(pipe) };
            continue;
        };

        if let Command::Quit { keep_server: false } = command {
            // Acknowledge before the UI thread destroys the window. A keep
            // request, in contrast, keeps this pipe alive.
            let _ = write_line(pipe, &ok_response());
            unsafe {
                DisconnectNamedPipe(pipe);
                CloseHandle(pipe);
            }
            let (reply, _receiver) = mpsc::channel();
            let _ = sender.send(Request { command, reply });
            unsafe { PostMessageW(hwnd as HWND, win::WM_CONTROL, 0, 0) };
            break;
        }

        let (reply, response) = mpsc::channel();
        if sender.send(Request { command, reply }).is_err() {
            let _ = write_line(pipe, &error_response("tray is shutting down"));
            unsafe {
                DisconnectNamedPipe(pipe);
                CloseHandle(pipe);
            }
            break;
        }
        unsafe { PostMessageW(hwnd as HWND, win::WM_CONTROL, 0, 0) };
        let response = response
            .recv_timeout(RESPONSE_TIMEOUT)
            .unwrap_or_else(|_| error_response("tray did not respond"));
        let _ = write_line(pipe, &response);
        unsafe { DisconnectNamedPipe(pipe) };
    }
}

fn parse_request(line: &str) -> Option<Command> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("v").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    match value.get("cmd").and_then(Value::as_str)? {
        "status" => Some(Command::Status),
        "open" => Some(Command::Open),
        "start" => Some(Command::Start),
        "stop" => Some(Command::Stop),
        "restart" => Some(Command::Restart),
        "reload" => Some(Command::Reload),
        "show" => Some(Command::Show),
        "quit" => Some(Command::Quit {
            keep_server: value
                .get("keep_server")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        _ => None,
    }
}

pub fn ok_response() -> String {
    json!({"v": 1, "ok": true}).to_string()
}

pub fn error_response(message: &str) -> String {
    json!({"v": 1, "ok": false, "error": message}).to_string()
}

/// The reloaded settings took effect, but some of them wait for a later start.
pub fn reload_response(
    error: Option<String>,
    warnings: &[String],
    service_restart: bool,
    tray_restart: bool,
) -> String {
    match error {
        Some(error) => error_response(&error),
        None => json!({
            "v": 1,
            "ok": true,
            "warnings": warnings,
            "service_restart": service_restart,
            "tray_restart": tray_restart,
        })
        .to_string(),
    }
}

pub fn status_response(app: &App) -> String {
    let state = match app.server.state() {
        crate::state::ServerState::Stopped => "stopped",
        crate::state::ServerState::Starting => "starting",
        crate::state::ServerState::Running => "running",
        crate::state::ServerState::External => "external",
        crate::state::ServerState::Unmanaged => "unmanaged",
        crate::state::ServerState::Restarting => "restarting",
        crate::state::ServerState::Failed => "failed",
    };
    let mut value = json!({
        "v": 1,
        "ok": true,
        "state": state,
        "owned": app.server.state().is_owned(),
        "pid": app.server.pid(),
        "port": app.server.port(),
        "profile": app.server.profile(),
        "version": app.server.version(),
        "uptime_secs": app.server.uptime_secs(),
        "has_token": app.server.has_token(),
    });
    if let Some(error) = app.server.last_error() {
        value["error"] = json!(error);
    }
    value.to_string()
}

fn accept(pipe: HANDLE) -> bool {
    loop {
        let ok = unsafe { ConnectNamedPipe(pipe, ptr::null_mut()) };
        if ok != 0 {
            return true;
        }
        match unsafe { GetLastError() } {
            ERROR_PIPE_CONNECTED => return true,
            // The client connected and vanished before the handshake finished.
            // Reuse the same instance instead of killing the control plane.
            ERROR_NO_DATA => {
                unsafe { DisconnectNamedPipe(pipe) };
                continue;
            }
            _ => return false,
        }
    }
}

fn read_line(pipe: HANDLE) -> Option<String> {
    let mut data = Vec::new();
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    loop {
        let mut available = 0u32;
        let ok = unsafe {
            PeekNamedPipe(
                pipe,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut available,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            break;
        }
        if available == 0 {
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(READ_POLL);
            continue;
        }
        let mut chunk = [0u8; 512];
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                pipe,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut read,
                ptr::null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..read as usize]);
        if data.len() > REQUEST_LIMIT || data.contains(&b'\n') {
            break;
        }
    }
    let text = String::from_utf8(data).ok()?;
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

fn write_line(pipe: HANDLE, text: &str) -> bool {
    let data = format!("{text}\n");
    let mut written = 0u32;
    let ok = unsafe {
        WriteFile(
            pipe,
            data.as_ptr(),
            data.len() as u32,
            &mut written,
            ptr::null_mut(),
        )
    };
    if ok == 0 || written as usize != data.len() {
        return false;
    }
    unsafe { FlushFileBuffers(pipe) != 0 }
}

fn create_pipe(name: &str) -> Option<HANDLE> {
    let name = wide(name);
    let sddl = wide(SDDL);
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let mut size = 0u32;
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            &mut size,
        )
    };
    if ok == 0 || descriptor.is_null() {
        return None;
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let pipe = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            &attributes,
        )
    };
    unsafe { LocalFree(descriptor) };
    (!pipe.is_null()).then_some(pipe)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
