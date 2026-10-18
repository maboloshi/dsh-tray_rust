//! DPAPI-protected cache of the authenticated dsh URL.
//!
//! The cache is bound to a concrete process (pid + creation time) and port, so
//! a restarted dsh cannot inherit an old token. The URL is encrypted with the
//! current Windows user's DPAPI key and is never written to logs or status.

use std::path::{Path, PathBuf};
use std::ptr;
use std::slice;

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

use crate::dsh::discover::{self, DshInstance};

const CACHE_VERSION: u32 = 1;
const ENTROPY: &[u8] = b"dsh-tray/session/v1";
const MAX_BLOB: usize = 16 * 1024;

/// Persist the URL for a live process. Errors never contain the URL.
pub fn save(pid: u32, created: u64, port: u16, url: &str) -> Result<(), String> {
    let path = session_path();
    save_to(&path, pid, created, port, url)
}

/// Return the cached URL only when the same process and port still own it.
pub fn load_for(instance: &DshInstance) -> Option<String> {
    let path = session_path();
    load_from(&path, instance)
}

/// Remove the cache when the service is stopped or its process disappears.
pub fn clear() {
    let path = session_path();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("tmp"));
}

fn session_path() -> PathBuf {
    crate::paths::local_dir().join("session.bin")
}

fn save_to(path: &Path, pid: u32, created: u64, port: u16, url: &str) -> Result<(), String> {
    if pid == 0 || !url_matches(url, port) {
        return Err("invalid session record".to_string());
    }
    let record = json!({
        "v": CACHE_VERSION,
        "pid": pid,
        "created": created,
        "port": port,
        "url": url,
    });
    let plain = serde_json::to_vec(&record).map_err(|_| "cannot encode session".to_string())?;
    let encrypted = protect(&plain)?;
    write_atomic(path, &encrypted)
}

fn load_from(path: &Path, instance: &DshInstance) -> Option<String> {
    let created = instance.created?;
    let encrypted = std::fs::read(path).ok()?;
    let valid = (|| {
        if encrypted.len() > MAX_BLOB {
            return None;
        }
        let plain = unprotect(&encrypted)?;
        let record: Value = serde_json::from_slice(&plain).ok()?;
        if record.get("v")?.as_u64()? != CACHE_VERSION as u64 {
            return None;
        }
        if record.get("pid")?.as_u64()? != instance.pid as u64 {
            return None;
        }
        if record.get("created")?.as_u64()? != created {
            return None;
        }
        if record.get("port")?.as_u64()? != instance.port as u64 {
            return None;
        }
        let url = record.get("url")?.as_str()?;
        if !url_matches(url, instance.port) {
            return None;
        }
        if discover::process_created(instance.pid) != Some(created) {
            return None;
        }
        Some(url.to_string())
    })();

    if valid.is_none() {
        let _ = std::fs::remove_file(path);
    }
    valid
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "cannot create cache directory".to_string())?;
    }
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, data).map_err(|_| "cannot write session cache".to_string())?;
    if path.exists() {
        std::fs::remove_file(path).map_err(|_| "cannot replace session cache".to_string())?;
    }
    std::fs::rename(&temp, path).map_err(|_| "cannot install session cache".to_string())
}

/// Accept only an HTTP(S) loopback URL whose port and token query match.
pub fn url_matches(url: &str, port: u16) -> bool {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let expected_v4 = format!("127.0.0.1:{port}");
    let expected_name = format!("localhost:{port}");
    let expected_v6 = format!("[::1]:{port}");
    if authority != expected_v4 && authority != expected_name && authority != expected_v6 {
        return false;
    }
    url.contains("token=")
}

fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
    unsafe {
        let input = blob(plain);
        let entropy = blob(ENTROPY);
        let mut output: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let ok = CryptProtectData(
            &input,
            ptr::null(),
            &entropy,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok == 0 {
            return Err("DPAPI protect failed".to_string());
        }
        let data = output_bytes(&output);
        LocalFree(output.pbData.cast());
        Ok(data)
    }
}

fn unprotect(encrypted: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = blob(encrypted);
        let entropy = blob(ENTROPY);
        let mut output: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let mut description: *mut u16 = ptr::null_mut();
        let ok = CryptUnprotectData(
            &input,
            &mut description,
            &entropy,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if !description.is_null() {
            LocalFree(description.cast());
        }
        if ok == 0 {
            return None;
        }
        let data = output_bytes(&output);
        LocalFree(output.pbData.cast());
        Some(data)
    }
}

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    }
}

unsafe fn output_bytes(output: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if output.pbData.is_null() || output.cbData == 0 {
        return Vec::new();
    }
    unsafe { slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("dsh-tray-token-tests");
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir.join(name)
    }

    fn current_instance(created_offset: u64) -> DshInstance {
        let info = discover::process_info(std::process::id()).expect("process info");
        DshInstance {
            pid: std::process::id(),
            port: 39876,
            created: info.created.map(|value| value + created_offset),
        }
    }

    #[test]
    fn dpapi_round_trip() {
        let plain = b"token cache test";
        let encrypted = protect(plain).expect("protect");
        assert_ne!(encrypted, plain);
        assert_eq!(unprotect(&encrypted).as_deref(), Some(plain.as_slice()));
    }

    #[test]
    fn cache_is_bound_to_pid_and_creation_time() {
        const URL: &str = "http://127.0.0.1:39876/?token=secret";
        let path = temp_path("session-roundtrip.bin");
        let _ = std::fs::remove_file(&path);
        let instance = current_instance(0);
        save_to(&path, instance.pid, instance.created.unwrap(), 39876, URL).expect("save");
        assert_eq!(load_from(&path, &instance).as_deref(), Some(URL));

        let stale = current_instance(1);
        assert_eq!(load_from(&path, &stale), None);
        assert!(!path.exists(), "invalid cache must be removed");
    }

    #[test]
    fn rejects_non_loopback_or_wrong_port() {
        assert!(url_matches("http://127.0.0.1:39876/?token=x", 39876));
        assert!(url_matches("http://localhost:39876/?token=x", 39876));
        assert!(url_matches("http://[::1]:39876/?token=x", 39876));
        assert!(!url_matches("http://127.0.0.1:39876/", 39876));
        assert!(!url_matches("http://127.0.0.1:3080/?token=x", 39876));
        assert!(!url_matches("http://example.com:39876/?token=x", 39876));
        assert!(!url_matches("file:///tmp/token", 39876));
    }
}
