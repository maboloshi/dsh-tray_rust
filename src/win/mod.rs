//! Win32 glue: hidden message window, notification-area icon, popup menu
//! plumbing, dark-mode opt-in and the message loop.

pub mod autostart;
pub mod menu;
pub mod shell;

use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW, ProcessMemoryPriority,
    SetProcessInformation, SetProcessWorkingSetSize,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS,
    NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, HICON, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetWindowLongPtrW, TranslateMessage, WM_APP, WM_CONTEXTMENU,
    WM_DESTROY, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::app::App;
use crate::i18n::{self, Lang};
use crate::settings::DarkMenu;

pub const WM_TRAY: u32 = WM_APP + 1;
pub const WM_UPDATE_EVENT: u32 = WM_APP + 2;
pub const WM_CONTROL: u32 = WM_APP + 3;
pub const WM_TOKEN_EVENT: u32 = WM_APP + 4;
pub const WM_DISCOVERY_EVENT: u32 = WM_APP + 5;
const TRAY_ID: u32 = 1;

/// The event a keyboard activation sends besides `NIN_SELECT`. `windows-sys`
/// exports `NIN_SELECT` and `NINF_KEY` but not the combination the shell
/// documents as `NIN_KEYSELECT`, which is Enter specifically.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

/// Create the (never shown) window that owns the tray icon and receives menu
/// commands. `app` must outlive the window.
pub fn create_message_window(app: *mut App, lang: Lang) -> Result<HWND, String> {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide("DshTrayMessageWindow");
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            // A tool window never appears in the taskbar or Alt+Tab; the tray is
            // the only UI this process should expose.
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(i18n::t(lang).err_window_create.to_string());
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        Ok(hwnd)
    }
}

/// Tell the memory manager this process is background work: its pages are
/// trimmed before those of foreground applications under memory pressure.
/// Best-effort; older systems simply keep the default priority.
pub fn apply_background_memory_policy() {
    let priority = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: MEMORY_PRIORITY_LOW,
    };
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessMemoryPriority,
            (&priority as *const MEMORY_PRIORITY_INFORMATION).cast(),
            std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        );
    }
}

/// Drop the process working set after the tray is hidden. The service keeps
/// running; only this UI process pages out until the next show/open.
pub fn trim_working_set() {
    unsafe {
        // SIZE_T(-1), SIZE_T(-1) asks Windows to trim the working set now.
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn add_icon(hwnd: HWND, icon: HICON, tooltip: &str) -> bool {
    unsafe {
        let mut data = icon_data(hwnd, icon, tooltip);
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        if Shell_NotifyIconW(NIM_SETVERSION, &data) == 0 {
            Shell_NotifyIconW(NIM_DELETE, &data);
            return false;
        }
        true
    }
}

pub fn update_icon(hwnd: HWND, icon: HICON, tooltip: &str, focused: bool) {
    unsafe {
        let data = icon_data(hwnd, icon, tooltip);
        Shell_NotifyIconW(NIM_MODIFY, &data);
        if focused {
            Shell_NotifyIconW(NIM_SETFOCUS, &data);
        }
    }
}

pub fn remove_icon(hwnd: HWND) {
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = TRAY_ID;
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

/// Wake the UI thread after an update worker finishes.
pub fn post_update_event(hwnd: HWND) {
    unsafe {
        PostMessageW(hwnd, WM_UPDATE_EVENT, 0, 0);
    }
}

/// Wake the UI thread after a background token lookup finishes.
pub fn post_token_event(hwnd: HWND) {
    unsafe {
        PostMessageW(hwnd, WM_TOKEN_EVENT, 0, 0);
    }
}

/// Wake the UI thread after a background port inspection finishes.
pub fn post_discovery_event(hwnd: HWND) {
    unsafe {
        PostMessageW(hwnd, WM_DISCOVERY_EVENT, 0, 0);
    }
}

/// A GUI-subsystem binary has no console until it borrows the parent's.
pub fn attach_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn icon_data(hwnd: HWND, icon: HICON, tooltip: &str) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = TRAY_ID;
    // `NIF_SHOWTIP` is required with `NOTIFYICON_VERSION_4`; without it the shell
    // suppresses the standard tooltip and the icon silently has no hover text.
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = WM_TRAY;
    data.hIcon = icon;
    // `szTip` is a fixed 128-unit buffer that the shell expects to be NUL
    // terminated, so truncate by UTF-16 units and leave room for the terminator.
    let tip = fit_tip(tooltip, data.szTip.len() - 1);
    data.szTip[..tip.len()].copy_from_slice(&tip);
    data
}

/// Fit the hover text into the shell's fixed `szTip` buffer. A cut is marked
/// with `…` and never splits a surrogate pair, so an unexpectedly long line
/// ends visibly instead of mid-word.
fn fit_tip(text: &str, limit: usize) -> Vec<u16> {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() <= limit {
        return units;
    }
    let mut cut = limit.saturating_sub(1);
    while cut > 0 && (0xD800..0xDC00).contains(&units[cut - 1]) {
        cut -= 1;
    }
    let mut tip = units[..cut].to_vec();
    tip.push(0x2026);
    tip
}

/// Values `SetPreferredAppMode` accepts. The enum is undocumented and uxtheme
/// exports the setter by ordinal only, so the numbers are what we have.
const APP_MODE_DEFAULT: i32 = 0;
const APP_MODE_FORCE_DARK: i32 = 2;

fn uxtheme() -> HMODULE {
    static MODULE: OnceLock<isize> = OnceLock::new();
    *MODULE.get_or_init(|| unsafe { LoadLibraryW(wide("uxtheme.dll").as_ptr()) as isize })
        as HMODULE
}

/// Apply the menu theme. Called at startup and again whenever Windows reports
/// that the immersive colour set changed.
pub fn apply_dark_mode(hwnd: HWND, preference: DarkMenu) {
    let dark = match preference {
        DarkMenu::Always => true,
        DarkMenu::Never => false,
        DarkMenu::Auto => apps_use_dark_theme(),
    };
    unsafe {
        let module = uxtheme();
        if module.is_null() {
            return;
        }
        type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
        type AllowDarkModeForWindow = unsafe extern "system" fn(HWND, i32) -> i32;
        type SetWindowTheme = unsafe extern "system" fn(HWND, *const u16, *const u16) -> i32;
        type FlushMenuThemes = unsafe extern "system" fn();

        if let Some(proc) = GetProcAddress(module, c"SetPreferredAppMode".as_ptr() as *const u8)
            .or_else(|| GetProcAddress(module, 135 as *const u8))
        {
            let set_mode: SetPreferredAppMode = std::mem::transmute(proc);
            set_mode(if dark {
                APP_MODE_FORCE_DARK
            } else {
                APP_MODE_DEFAULT
            });
        }
        if let Some(proc) = GetProcAddress(module, c"AllowDarkModeForWindow".as_ptr() as *const u8)
            .or_else(|| GetProcAddress(module, 133 as *const u8))
        {
            let allow: AllowDarkModeForWindow = std::mem::transmute(proc);
            allow(hwnd, i32::from(dark));
        }
        if let Some(proc) = GetProcAddress(module, c"SetWindowTheme".as_ptr() as *const u8) {
            let set_theme: SetWindowTheme = std::mem::transmute(proc);
            let theme = wide(if dark { "DarkMode_Explorer" } else { "" });
            set_theme(hwnd, theme.as_ptr(), std::ptr::null());
        }
        if let Some(proc) = GetProcAddress(module, c"FlushMenuThemes".as_ptr() as *const u8)
            .or_else(|| GetProcAddress(module, 136 as *const u8))
        {
            let flush: FlushMenuThemes = std::mem::transmute(proc);
            flush();
        }
    }
}

fn apps_use_dark_theme() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|light| light == 0)
        .unwrap_or(false)
}

pub fn run_message_loop() -> i32 {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        message.wParam as i32
    }
}

/// Fatal startup errors have no tray icon yet, so they need a message box.
pub fn fatal(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("DSH Tray").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn warning(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(message).as_ptr(),
            wide("DSH Tray").as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}

pub fn about(hwnd: HWND, message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    unsafe {
        MessageBoxW(
            hwnd,
            wide(message).as_ptr(),
            wide("DSH Tray").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let app = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if app.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        match msg {
            WM_TRAY => {
                on_tray_event(app, wparam, lparam);
                0
            }
            WM_TIMER => {
                (*app).tick();
                0
            }
            WM_UPDATE_EVENT => {
                (*app).on_update_event();
                0
            }
            WM_CONTROL => {
                (*app).on_control();
                0
            }
            WM_TOKEN_EVENT => {
                (*app).on_token_event();
                0
            }
            WM_DISCOVERY_EVENT => {
                (*app).on_discovery_event();
                0
            }
            WM_DESTROY => {
                remove_icon(hwnd);
                PostQuitMessage(0);
                0
            }
            other if other == taskbar_created() => {
                (*app).re_add_icon();
                0
            }
            WM_SETTINGCHANGE => {
                (*app).apply_theme();
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrayAction {
    Open,
    Menu,
    Ignore,
}

/// Only version-4 semantic notifications are acted on. Explorer also forwards
/// the legacy mouse message (`WM_LBUTTONUP` / `WM_RBUTTONUP`) for the same
/// physical interaction, so handling both would run the action twice (two
/// browser tabs, two popup menus).
fn tray_action(event: u32) -> TrayAction {
    match event {
        NIN_SELECT | NIN_KEYSELECT => TrayAction::Open,
        WM_CONTEXTMENU => TrayAction::Menu,
        _ => TrayAction::Ignore,
    }
}

fn on_tray_event(app: *mut App, wparam: WPARAM, lparam: LPARAM) {
    unsafe {
        // NOTIFYICON_VERSION_4: the low word of lparam is the event and wparam
        // packs x/y.
        let event = (lparam & 0xffff) as u32;
        match tray_action(event) {
            TrayAction::Open => {
                (*app).open_ui();
                return;
            }
            TrayAction::Menu => {}
            TrayAction::Ignore => return,
        }
        let x = (wparam & 0xffff) as i16 as i32;
        let y = ((wparam >> 16) & 0xffff) as i16 as i32;
        let (x, y) = if x < 0 || y < 0 {
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            (point.x, point.y)
        } else {
            (x, y)
        };
        (*app).show_menu(x, y);
    }
}

fn taskbar_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_RBUTTONUP};

    use super::*;

    #[test]
    fn only_version_4_notifications_are_acted_on() {
        assert_eq!(tray_action(NIN_SELECT), TrayAction::Open);
        assert_eq!(tray_action(NIN_KEYSELECT), TrayAction::Open);
        assert_eq!(tray_action(WM_CONTEXTMENU), TrayAction::Menu);
        // Explorer forwards these for the same gesture; acting on them too is
        // what opened two browser tabs.
        assert_eq!(tray_action(WM_LBUTTONUP), TrayAction::Ignore);
        assert_eq!(tray_action(WM_RBUTTONUP), TrayAction::Ignore);
    }

    #[test]
    fn a_short_tooltip_is_untouched() {
        let tip = fit_tip("DSH · running", 127);
        assert_eq!(String::from_utf16(&tip).unwrap(), "DSH · running");
    }

    #[test]
    fn a_long_tooltip_ends_with_an_ellipsis_inside_the_buffer() {
        let text = "汉".repeat(200);
        let tip = fit_tip(&text, 127);
        assert_eq!(tip.len(), 127);
        assert_eq!(tip.last(), Some(&0x2026));
    }

    #[test]
    fn a_cut_never_splits_a_surrogate_pair() {
        // "🐳" is one char outside the BMP: two UTF-16 units.
        let text = format!("{}{}", "a".repeat(10), "🐳".repeat(10));
        let tip = fit_tip(&text, 12);
        let text = String::from_utf16(&tip).unwrap();
        assert!(text.ends_with('…'), "{text}");
        assert!(!text.chars().any(|ch| ch == '\u{FFFD}'), "{text}");
    }
}
