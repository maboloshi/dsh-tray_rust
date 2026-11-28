//! Identify who owns a listening port and whether it is the configured dsh.
//!
//! Recognition is deliberately strict: a listener is an external dsh only when
//! its command line is the npm package's `bin.js` booting the configured
//! profile *and* `GET /` answers `401` with the fixed authentication text.
//! Anything else is reported as another program occupying the port.

use std::ffi::c_void;
use std::path::Path;
use std::ptr;
use std::slice;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, LocalFree, UNICODE_STRING,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

use crate::settings::Settings;

/// The stable prefix of the body older dsh releases return for an
/// unauthenticated request.
pub const AUTH_BODY: &str = "dsh web authentication required";
/// dsh 0.2.3 answers the same 401 with a sign-in page; this element is its
/// stable marker.
pub const AUTH_PAGE_MARKER: &str = "dsh-device-pairing";

const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
const HTTP_TIMEOUT_MS: i32 = 700;
/// The sign-in page carries its marker well past the head of the document.
const BODY_LIMIT: usize = 8 * 1024;
/// A wildcard (0.0.0.0) bind is stored as zero in the MIB table.
const LISTEN_ANY_ADDR: u32 = 0;
/// MIB rows keep the address in network byte order; read through native bytes so
/// `127.0.0.1` compares correctly on little-endian Windows.
const LISTEN_LOOPBACK_ADDR: u32 = u32::from_ne_bytes([127, 0, 0, 1]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DshInstance {
    pub pid: u32,
    pub port: u16,
    /// Process creation time in 100 ns FILETIME units, used by the token cache.
    pub created: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherReason {
    /// The process exists but does not look like `node ...\@deepseek-ai\dsh\lib\bin.js <profile>`.
    CommandLine,
    /// The command line matches but `GET /` is not dsh's authentication response.
    Fingerprint,
    /// The process could not be opened or its command line could not be read.
    AccessDenied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OtherInstance {
    pub pid: u32,
    pub port: u16,
    pub name: Option<String>,
    pub reason: OtherReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    /// No listener on the port.
    Free,
    /// A dsh web server for the configured profile.
    Dsh(DshInstance),
    /// Some other program, or a dsh instance we cannot verify.
    Other(OtherInstance),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: Option<String>,
    pub command_line: Option<String>,
    pub created: Option<u64>,
}

/// Classify the process listening on `port`.
pub fn inspect(settings: &Settings, port: u16) -> Endpoint {
    let profile = if settings.dsh.profile.trim().is_empty() {
        "web"
    } else {
        settings.dsh.profile.trim()
    };
    inspect_profile(profile, port)
}

/// Classify a listener against an explicit profile name.
pub fn inspect_profile(profile: &str, port: u16) -> Endpoint {
    let Some(pid) = listener_pid(port) else {
        return Endpoint::Free;
    };

    let info = match process_info(pid) {
        Ok(info) => info,
        Err(_) => {
            return Endpoint::Other(OtherInstance {
                pid,
                port,
                name: None,
                reason: OtherReason::AccessDenied,
            });
        }
    };

    let Some(command_line) = info.command_line.as_deref() else {
        return Endpoint::Other(OtherInstance {
            pid,
            port,
            name: info.name,
            reason: OtherReason::AccessDenied,
        });
    };
    if !command_line_matches(command_line, profile) {
        return Endpoint::Other(OtherInstance {
            pid,
            port,
            name: info.name,
            reason: OtherReason::CommandLine,
        });
    }
    if !probe(port) {
        return Endpoint::Other(OtherInstance {
            pid,
            port,
            name: info.name,
            reason: OtherReason::Fingerprint,
        });
    }

    Endpoint::Dsh(DshInstance {
        pid,
        port,
        created: info.created,
    })
}

/// Command-line-only match for a listener. Used inside the self-restart window
/// where an HTTP probe would freeze the UI thread once per second; the process
/// fingerprint is enough to recognise the replacement we already own.
pub fn match_listener(profile: &str, port: u16) -> Option<DshInstance> {
    let pid = listener_pid(port)?;
    let info = process_info(pid).ok()?;
    let command_line = info.command_line.as_deref()?;
    command_line_matches(command_line, profile).then_some(DshInstance {
        pid,
        port,
        created: info.created,
    })
}

/// Find the IPv4 process id owning a listening TCP port.
///
/// Only loopback- and wildcard-bound listeners count: a program bound to a LAN
/// address is not reachable at `127.0.0.1:port`, so it is not the dsh the tray
/// talks to.
pub fn listener_pid(port: u16) -> Option<u32> {
    let rows = listening_rows()?;
    rows.into_iter()
        .find(|row| {
            u16::from_be((row.dwLocalPort & 0xffff) as u16) == port
                && listens_on_loopback(row.dwLocalAddr)
        })
        .map(|row| row.dwOwningPid)
}

/// Whether a MIB local address is reachable through loopback.
fn listens_on_loopback(address: u32) -> bool {
    address == LISTEN_ANY_ADDR || address == LISTEN_LOOPBACK_ADDR
}

fn listening_rows() -> Option<Vec<MIB_TCPROW_OWNER_PID>> {
    unsafe {
        let mut size = 0u32;
        let mut result = GetExtendedTcpTable(
            ptr::null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if result != 0 && result != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }

        for _ in 0..3 {
            size = size.max(std::mem::size_of::<u32>() as u32);
            let words = (size as usize).div_ceil(std::mem::size_of::<usize>());
            let mut buffer = vec![0usize; words];
            let mut length = (buffer.len() * std::mem::size_of::<usize>()) as u32;
            result = GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut length,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
            if result == ERROR_INSUFFICIENT_BUFFER {
                size = length;
                continue;
            }
            if result != 0 {
                return None;
            }

            let table = &*(buffer.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
            let rows = slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
            return Some(rows.to_vec());
        }
        None
    }
}

/// Read name, command line and creation time for a process.
pub fn process_info(pid: u32) -> Result<ProcessInfo, String> {
    if pid == 0 {
        return Err("invalid pid".to_string());
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(format!("cannot open process {pid}"));
        }
        let name = query_process_name(handle);
        let command_line = query_command_line(handle).ok();
        let created = query_created(handle);
        CloseHandle(handle);
        Ok(ProcessInfo {
            pid,
            name,
            command_line,
            created,
        })
    }
}

/// Read only the creation time of a process, for token-cache validation.
pub fn process_created(pid: u32) -> Option<u64> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let created = query_created(handle);
        CloseHandle(handle);
        created
    }
}

/// Check `node ...\@deepseek-ai\dsh\lib\bin.js <profile>` in either the
/// positional `dsh web` or the explicit `dsh --profile web` form.
pub fn command_line_matches(command_line: &str, profile: &str) -> bool {
    let Some(args) = split_command_line(command_line) else {
        return false;
    };
    args_match(&args, profile)
}

fn args_match(args: &[String], profile: &str) -> bool {
    if args.len() < 2 || !is_dsh_bin(&args[1]) {
        return false;
    }

    let mut selected: Option<&str> = None;
    let mut index = 2;
    while index < args.len() {
        let argument = &args[index];
        match argument.as_str() {
            "--profile" => {
                let Some(value) = args.get(index + 1) else {
                    return false;
                };
                if selected.is_some() {
                    return false;
                }
                selected = Some(value);
                index += 2;
            }
            "--patch" | "--from-default-profile" => {
                index += 2;
            }
            _ => {
                if let Some(value) = profile_assignment(argument) {
                    if selected.is_some() {
                        return false;
                    }
                    selected = Some(value);
                    index += 1;
                } else if argument.starts_with('-') {
                    index += 1;
                } else {
                    if selected.is_none() {
                        selected = Some(argument);
                    }
                    // The first positional argument starts the app's own arguments.
                    break;
                }
            }
        }
    }

    selected == Some(profile)
}

/// The `--profile=web` / `-p=web` spelling; an empty value selects nothing.
fn profile_assignment(argument: &str) -> Option<&str> {
    let value = argument
        .strip_prefix("--profile=")
        .or_else(|| argument.strip_prefix("-p="))?;
    (!value.is_empty()).then_some(value)
}

/// dsh ships two layouts: npm's `@deepseek-ai/dsh/lib/bin.js` and dshvm's
/// `<version>/apps/cli/lib/bin.js`. Both end in `lib/bin.js`.
fn is_dsh_bin(argument: &str) -> bool {
    let parts: Vec<String> = Path::new(argument)
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    let ends_with = |expected: &[&str]| {
        parts.len() >= expected.len()
            && parts[parts.len() - expected.len()..]
                .iter()
                .zip(expected)
                .all(|(actual, expected)| actual == expected)
    };
    ends_with(&["@deepseek-ai", "dsh", "lib", "bin.js"])
        || ends_with(&["apps", "cli", "lib", "bin.js"])
}

fn split_command_line(command_line: &str) -> Option<Vec<String>> {
    let wide: Vec<u16> = command_line
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut count = 0i32;
        let argv = CommandLineToArgvW(wide.as_ptr(), &mut count);
        if argv.is_null() || count < 0 {
            return None;
        }
        let args = slice::from_raw_parts(argv, count as usize)
            .iter()
            .map(|arg| {
                if arg.is_null() {
                    String::new()
                } else {
                    let length = (0..).take_while(|&i| *arg.add(i) != 0).count();
                    String::from_utf16_lossy(slice::from_raw_parts(*arg, length))
                }
            })
            .collect();
        LocalFree(argv.cast());
        Some(args)
    }
}

unsafe fn query_process_name(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length) };
    if ok == 0 || length == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

unsafe fn query_command_line(handle: HANDLE) -> Result<String, String> {
    unsafe {
        let mut needed = 0u32;
        let status = NtQueryInformationProcess(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            ptr::null_mut(),
            0,
            &mut needed,
        );
        if needed == 0 {
            return Err(format!("NtQueryInformationProcess failed: {status:#x}"));
        }

        let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buffer = vec![0usize; words];
        let mut written = 0u32;
        let status = NtQueryInformationProcess(
            handle,
            PROCESS_COMMAND_LINE_INFORMATION,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * std::mem::size_of::<usize>()) as u32,
            &mut written,
        );
        if status < 0 {
            return Err(format!("NtQueryInformationProcess failed: {status:#x}"));
        }

        let text = ptr::read_unaligned(buffer.as_ptr() as *const UNICODE_STRING);
        if text.Buffer.is_null() || text.Length == 0 {
            return Err("empty command line".to_string());
        }
        let units = text.Length as usize / 2;
        let value = String::from_utf16_lossy(slice::from_raw_parts(text.Buffer, units));
        Ok(value.trim_end_matches('\0').to_string())
    }
}

unsafe fn query_created(handle: HANDLE) -> Option<u64> {
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = creation;
    let mut kernel = creation;
    let mut user = creation;
    let ok = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    Some(((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
}

/// `GET /` on loopback and accept only dsh's 401 authentication response.
pub fn probe(port: u16) -> bool {
    unsafe {
        let Some(session) = WinHttpHandle::new(WinHttpOpen(
            wide("dsh-tray/0.1").as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )) else {
            return false;
        };
        WinHttpSetTimeouts(
            session.raw(),
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS,
            HTTP_TIMEOUT_MS * 2,
        );
        let Some(connect) = WinHttpHandle::new(WinHttpConnect(
            session.raw(),
            wide("127.0.0.1").as_ptr(),
            port,
            0,
        )) else {
            return false;
        };
        let Some(request) = WinHttpHandle::new(WinHttpOpenRequest(
            connect.raw(),
            wide("GET").as_ptr(),
            wide("/").as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
        )) else {
            return false;
        };

        if WinHttpSendRequest(request.raw(), ptr::null(), 0, ptr::null(), 0, 0, 0) == 0 {
            return false;
        }
        if WinHttpReceiveResponse(request.raw(), ptr::null_mut()) == 0 {
            return false;
        }
        if query_status(request.raw()) != Some(401) {
            return false;
        }
        body_is_dsh(&read_body(request.raw()))
    }
}

fn query_status(request: *mut c_void) -> Option<u32> {
    let mut status = 0u32;
    let mut length = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut length,
            ptr::null_mut(),
        )
    };
    (ok != 0).then_some(status)
}

fn read_body(request: *mut c_void) -> String {
    let mut body = Vec::new();
    loop {
        let mut available = 0u32;
        let ok = unsafe { WinHttpQueryDataAvailable(request, &mut available) };
        if ok == 0 || available == 0 {
            break;
        }
        let take = (available as usize).min(BODY_LIMIT - body.len());
        if take == 0 {
            break;
        }
        let mut chunk = vec![0u8; take];
        let mut read = 0u32;
        let ok = unsafe {
            WinHttpReadData(
                request,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if ok == 0 || read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    String::from_utf8_lossy(&body).into_owned()
}

/// The body must start with the fixed dsh text; later versions may append.
pub fn body_is_dsh(body: &str) -> bool {
    let body = body.trim_start();
    body.starts_with(AUTH_BODY) || body.contains(AUTH_PAGE_MARKER)
}

struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }

    fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process_handle: HANDLE,
        process_information_class: u32,
        process_information: *mut c_void,
        process_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    const BIN: &str = r"C:\Users\x\.dsh-versions\dsh-0.2.1\@deepseek-ai\dsh\lib\bin.js";

    #[test]
    fn accepts_positional_and_explicit_profile() {
        assert!(args_match(&args(&["node.exe", BIN, "web"]), "web"));
        assert!(args_match(
            &args(&[
                "node.exe",
                BIN,
                "--profile",
                "web",
                "--no-open",
                "--port",
                "39876"
            ]),
            "web"
        ));
        assert!(command_line_matches(
            r#""C:\Program Files\nodejs\node.exe" "C:\Users\x\node_modules\@deepseek-ai\dsh\lib\bin.js" web"#,
            "web"
        ));
    }

    #[test]
    fn accepts_profile_assignment_forms() {
        assert!(args_match(
            &args(&["node.exe", BIN, "--profile=web"]),
            "web"
        ));
        assert!(args_match(
            &args(&["node.exe", BIN, "-p=web", "--no-open"]),
            "web"
        ));
    }

    #[test]
    fn rejects_conflicting_or_other_profile_assignments() {
        assert!(!args_match(
            &args(&["node.exe", BIN, "--profile", "web", "--profile=tui"]),
            "web"
        ));
        assert!(!args_match(
            &args(&["node.exe", BIN, "--profile=tui", "--profile", "web"]),
            "web"
        ));
        assert!(!args_match(
            &args(&["node.exe", BIN, "--profile=tui"]),
            "web"
        ));
        assert!(!args_match(&args(&["node.exe", BIN, "-p=tui"]), "web"));
        assert!(!args_match(&args(&["node.exe", BIN, "--profile="]), "web"));
    }

    #[test]
    fn accepts_both_bin_js_layouts() {
        assert!(is_dsh_bin(
            r"C:\Users\x\node_modules\@deepseek-ai\dsh\lib\bin.js"
        ));
        assert!(is_dsh_bin(
            r"C:\Users\x\.dsh-versions\dsh-0.2.3-alpha.1\apps\cli\lib\bin.js"
        ));
        assert!(is_dsh_bin("apps/cli/lib/bin.js"));
        assert!(!is_dsh_bin(r"C:\tmp\bin.js"));
        assert!(!is_dsh_bin(
            r"C:\Users\x\.dsh-versions\dsh-0.2.3-alpha.1\apps\cli\lib\evil.js"
        ));
        assert!(!is_dsh_bin(r"C:\x\@deepseek-ai\dsh\lib\evil.js"));
    }

    #[test]
    fn rejects_other_profiles_and_programs() {
        assert!(!args_match(&args(&["node.exe", BIN, "tui"]), "web"));
        assert!(!args_match(
            &args(&["node.exe", BIN, "--profile", "tui"]),
            "web"
        ));
        assert!(!args_match(
            &args(&["node.exe", r"C:\tmp\bin.js", "web"]),
            "web"
        ));
        assert!(!args_match(
            &args(&["node.exe", r"C:\x\@deepseek-ai\dsh\lib\evil.js", "web"]),
            "web"
        ));
        assert!(!args_match(&args(&[BIN, "web"]), "web"));
    }

    #[test]
    fn accepts_only_the_fixed_auth_body() {
        assert!(body_is_dsh(
            "dsh web authentication required; reopen the URL printed by dsh web.\n"
        ));
        assert!(body_is_dsh(
            "<!doctype html><html><body><dsh-device-pairing></dsh-device-pairing></body></html>"
        ));
        assert!(!body_is_dsh("Unauthorized"));
        assert!(!body_is_dsh("<html><body>401</body></html>"));
        assert!(!body_is_dsh(""));
    }

    #[test]
    fn finds_the_current_process_on_its_listening_port() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        assert_eq!(listener_pid(port), Some(std::process::id()));
    }

    #[test]
    fn only_loopback_and_wildcard_listeners_count() {
        assert!(listens_on_loopback(0));
        assert!(listens_on_loopback(u32::from_ne_bytes([127, 0, 0, 1])));
        assert!(!listens_on_loopback(u32::from_ne_bytes([192, 168, 1, 5])));
        assert!(!listens_on_loopback(u32::from_ne_bytes([127, 0, 0, 2])));
    }

    #[test]
    fn a_listener_bound_to_another_loopback_address_is_not_matched() {
        // Binding outside 127.0.0.1 proves the filter is not merely "any row".
        let Ok(listener) = TcpListener::bind(("127.0.0.2", 0)) else {
            return;
        };
        let port = listener.local_addr().expect("addr").port();
        assert_eq!(listener_pid(port), None);
    }

    #[test]
    fn a_non_dsh_listener_is_not_labelled_external_dsh() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        match inspect(&Settings::default(), port) {
            Endpoint::Other(other) => {
                assert_eq!(other.pid, std::process::id());
                assert_eq!(other.reason, OtherReason::CommandLine);
            }
            other => panic!("expected Other, got {other:?}"),
        }
    }

    #[test]
    fn reads_the_current_process_command_line() {
        let info = process_info(std::process::id()).expect("process info");
        assert!(info.name.is_some());
        assert!(info.command_line.is_some());
        assert!(info.created.is_some());
    }

    #[test]
    fn probe_accepts_a_dsh_401() {
        let port = serve("401 Unauthorized", "dsh web authentication required; ...\n");
        assert!(probe(port));
    }

    #[test]
    fn probe_rejects_a_non_dsh_response() {
        let port = serve("200 OK", "hello");
        assert!(!probe(port));
        let port = serve("401 Unauthorized", "Unauthorized");
        assert!(!probe(port));
    }

    #[test]
    fn unused_port_is_free() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        assert!(matches!(
            inspect(&Settings::default(), port),
            Endpoint::Free
        ));
    }

    fn serve(status: &str, body: &str) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let status = status.to_string();
        let body = body.to_string();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        port
    }
}
