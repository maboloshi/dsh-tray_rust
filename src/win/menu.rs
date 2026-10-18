//! Tray popup menu: built fresh from the current state, dispatched by command id.

use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_CHECKED, MF_DISABLED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TPM_WORKAREA, TrackPopupMenuEx, WM_NULL,
};

use crate::app::App;
use crate::i18n;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Start,
    Stop,
    Restart,
    OpenLog,
    OpenLogFolder,
    ToggleAutostart,
    OpenConfig,
    OpenDshHome,
    About,
    QuitKeep,
    QuitStop,
}

struct Menu {
    root: HMENU,
    submenus: Vec<HMENU>,
    actions: Vec<Action>,
}

impl Menu {
    fn build(app: &App) -> Option<Self> {
        let root = unsafe { CreatePopupMenu() };
        if root.is_null() {
            return None;
        }
        let mut menu = Self {
            root,
            submenus: Vec::new(),
            actions: Vec::new(),
        };
        let strings = i18n::t(app.lang);
        let state = app.server.state();

        menu.disabled(&app.status_line());
        menu.separator();
        menu.item(menu.root, strings.open_ui, Action::Open, true);
        menu.separator();
        menu.item(
            menu.root,
            strings.start,
            Action::Start,
            matches!(
                state,
                crate::state::ServerState::Stopped | crate::state::ServerState::Failed
            ),
        );
        menu.item(menu.root, strings.stop, Action::Stop, state.is_owned());
        menu.item(
            menu.root,
            strings.restart,
            Action::Restart,
            state.is_owned(),
        );
        menu.separator();

        let logs = menu.submenu(strings.log_menu);
        menu.item(logs, strings.open_log, Action::OpenLog, true);
        menu.item(logs, strings.open_log_folder, Action::OpenLogFolder, true);

        menu.checked(strings.autostart, Action::ToggleAutostart, app.autostart);
        menu.separator();

        let more = menu.submenu(strings.more_menu);
        menu.item(more, strings.open_config, Action::OpenConfig, true);
        menu.item(more, strings.open_dsh_home, Action::OpenDshHome, true);
        menu.item(more, strings.about, Action::About, true);

        let exit = menu.submenu(strings.exit_menu);
        menu.item(exit, strings.exit_keep, Action::QuitKeep, true);
        // The tray never terminates an external service (D9), so offering
        // "exit and stop" there would be a lie.
        menu.item(
            exit,
            strings.exit_stop,
            Action::QuitStop,
            state != crate::state::ServerState::External,
        );

        Some(menu)
    }

    fn item(&mut self, target: HMENU, text: &str, action: Action, enabled: bool) {
        self.actions.push(action);
        let id = self.actions.len();
        let flags = MF_STRING | if enabled { 0 } else { MF_DISABLED };
        let text = wide(text);
        unsafe {
            AppendMenuW(target, flags, id, text.as_ptr());
        }
    }

    fn checked(&mut self, text: &str, action: Action, checked: bool) {
        self.actions.push(action);
        let id = self.actions.len();
        let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
        let text = wide(text);
        unsafe {
            AppendMenuW(self.root, flags, id, text.as_ptr());
        }
    }

    fn disabled(&mut self, text: &str) {
        let text = wide(text);
        unsafe {
            AppendMenuW(self.root, MF_STRING | MF_DISABLED, 0, text.as_ptr());
        }
    }

    fn separator(&mut self) {
        unsafe {
            AppendMenuW(self.root, MF_SEPARATOR, 0, std::ptr::null());
        }
    }

    fn submenu(&mut self, text: &str) -> HMENU {
        let submenu = unsafe { CreatePopupMenu() };
        let label = wide(text);
        unsafe {
            AppendMenuW(self.root, MF_POPUP, submenu as usize, label.as_ptr());
        }
        self.submenus.push(submenu);
        submenu
    }

    fn action(&self, id: usize) -> Option<Action> {
        if id == 0 {
            return None;
        }
        self.actions.get(id - 1).copied()
    }

    fn destroy(self) {
        for submenu in self.submenus {
            unsafe { DestroyMenu(submenu) };
        }
        unsafe { DestroyMenu(self.root) };
    }
}

/// Build and show the menu, then dispatch the selection. The menu is destroyed
/// before the action runs: actions can pump messages (ShellExecute, dialogs).
pub fn show(app: &mut App, x: i32, y: i32) {
    let Some(menu) = Menu::build(app) else {
        return;
    };
    unsafe {
        SetForegroundWindow(app.hwnd);
    }
    let selected = unsafe {
        TrackPopupMenuEx(
            menu.root,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_WORKAREA,
            x,
            y,
            app.hwnd,
            std::ptr::null(),
        )
    };
    unsafe {
        PostMessageW(app.hwnd, WM_NULL, 0, 0);
    }
    let action = menu.action(selected as usize);
    menu.destroy();
    if let Some(action) = action {
        app.dispatch(action);
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}
