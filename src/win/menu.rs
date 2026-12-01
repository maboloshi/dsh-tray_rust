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
    Reload,
    OpenConfig,
    OpenDshHome,
    UseVersion(usize),
    CheckUpdate,
    InstallUpdate,
    About,
    QuitKeep,
    QuitDetach,
    QuitStop,
}

struct Menu {
    root: HMENU,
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
            actions: Vec::new(),
        };
        let strings = i18n::t(app.lang);
        let state = app.server.state();

        menu.explanation(&app.status_line());
        if let Some(hint) = app.failure_hint() {
            menu.explanation(hint);
        }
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
        if matches!(
            state,
            crate::state::ServerState::External | crate::state::ServerState::Unmanaged
        ) {
            // The three items above are intentionally disabled; say why so the
            // menu does not look broken.
            let text = if state == crate::state::ServerState::Unmanaged {
                strings.unmanaged_readonly
            } else {
                strings.external_readonly
            };
            menu.explanation(text);
        }
        menu.separator();

        let logs = menu.submenu(strings.log_menu);
        menu.item(logs, strings.open_log, Action::OpenLog, true);
        menu.item(logs, strings.open_log_folder, Action::OpenLogFolder, true);

        menu.checked(strings.autostart, Action::ToggleAutostart, app.autostart);
        menu.separator();

        let more = menu.submenu(strings.more_menu);
        menu.item(more, strings.reload_config, Action::Reload, true);
        menu.item(more, strings.open_config, Action::OpenConfig, true);
        menu.item(more, strings.open_dsh_home, Action::OpenDshHome, true);

        let versions = menu.submenu_at(more, strings.version_menu);
        if app.dshvm.is_some() {
            if app.installed.versions.is_empty() {
                menu.disabled_at(versions, strings.no_versions);
            } else {
                for (index, version) in app.installed.versions.iter().enumerate() {
                    menu.checked_at(
                        versions,
                        version,
                        Action::UseVersion(index),
                        app.installed.active.as_deref() == Some(version.as_str()),
                    );
                }
            }
            menu.separator_at(versions);
            if app.settings.update.channel == crate::settings::UpdateChannel::Pinned {
                menu.disabled_at(versions, strings.pinned_channel);
            } else if app.update_checking || app.update_installing {
                if app.update_installing {
                    if let Some(target) = &app.update_target {
                        menu.disabled_at(
                            versions,
                            &format!("{} {target}", strings.installing_update),
                        );
                    } else {
                        menu.disabled_at(versions, strings.installing_update);
                    }
                } else {
                    menu.disabled_at(versions, strings.checking_update);
                }
            } else {
                menu.item(versions, strings.check_update, Action::CheckUpdate, true);
                if let Some(target) = &app.update_target {
                    menu.item(
                        versions,
                        &format!("{} {target}", strings.install_update),
                        Action::InstallUpdate,
                        true,
                    );
                } else if app.update_tags.is_some() {
                    menu.disabled_at(versions, strings.up_to_date);
                }
            }
        } else {
            menu.disabled_at(versions, strings.no_dshvm);
        }

        menu.item(more, strings.about, Action::About, true);

        let exit = menu.submenu(strings.exit_menu);
        let plan = exit_plan(state);
        if plan.hide {
            menu.item(exit, strings.exit_keep, Action::QuitKeep, true);
        }
        if plan.detach {
            menu.item(exit, strings.exit_detach, Action::QuitDetach, true);
        }
        if plan.stop {
            // No service is running in the Stopped/Failed case, so "exit and
            // stop" would be half a lie; offer a plain "Exit" there.
            let label = if plan.hide {
                strings.exit_stop
            } else {
                strings.exit_plain
            };
            menu.item(exit, label, Action::QuitStop, true);
        }
        if plan.hide {
            // Hiding removes the icon, so say how to get it back next to the
            // action itself: a balloon would die together with the icon.
            menu.separator_at(exit);
            menu.explanation_at(exit, strings.exit_keep_hint);
        }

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
        self.checked_at(self.root, text, action, checked);
    }

    fn checked_at(&mut self, target: HMENU, text: &str, action: Action, checked: bool) {
        self.actions.push(action);
        let id = self.actions.len();
        let flags = MF_STRING | if checked { MF_CHECKED } else { 0 };
        let text = wide(text);
        unsafe {
            AppendMenuW(target, flags, id, text.as_ptr());
        }
    }

    /// A disabled note row under the root menu. A menu item cannot wrap, so a
    /// long explanation becomes several rows.
    fn explanation(&mut self, text: &str) {
        self.explanation_at(self.root, text);
    }

    fn explanation_at(&mut self, target: HMENU, text: &str) {
        for row in wrap_hint(text) {
            self.disabled_at(target, &row);
        }
    }

    fn disabled_at(&mut self, target: HMENU, text: &str) {
        let text = wide(text);
        unsafe {
            AppendMenuW(target, MF_STRING | MF_DISABLED, 0, text.as_ptr());
        }
    }

    fn separator(&mut self) {
        self.separator_at(self.root);
    }

    fn separator_at(&mut self, target: HMENU) {
        unsafe {
            AppendMenuW(target, MF_SEPARATOR, 0, std::ptr::null());
        }
    }

    fn submenu(&mut self, text: &str) -> HMENU {
        self.submenu_at(self.root, text)
    }

    fn submenu_at(&mut self, parent: HMENU, text: &str) -> HMENU {
        let submenu = unsafe { CreatePopupMenu() };
        let label = wide(text);
        unsafe {
            AppendMenuW(parent, MF_POPUP, submenu as usize, label.as_ptr());
        }
        submenu
    }

    fn action(&self, id: usize) -> Option<Action> {
        if id == 0 {
            return None;
        }
        self.actions.get(id - 1).copied()
    }

    fn destroy(self) {
        // DestroyMenu also releases every attached submenu.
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

/// What the Exit submenu may offer in the current state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExitPlan {
    /// "Hide tray (keep service)": keep the process, its Job and the stdio
    /// pipes alive for a service the tray started.
    hide: bool,
    /// "Exit (leave external service running)": drop the icon and kill only
    /// this process, because a read-only instance needs nothing kept alive.
    detach: bool,
    /// "Exit and stop service" / plain "Exit".
    stop: bool,
}

/// Hiding is the only way to let the service outlive the UI (D3/D24), so it is
/// offered exactly while the tray owns a live child. An external or unmanaged
/// dsh has no Job and no pipe of ours; there the honest action is to exit, not
/// to leave an invisible process behind (D28). Nothing to stop in Stopped/Failed.
fn exit_plan(state: crate::state::ServerState) -> ExitPlan {
    if state.is_owned() {
        ExitPlan {
            hide: true,
            detach: false,
            stop: true,
        }
    } else if state.is_active() {
        ExitPlan {
            hide: false,
            detach: true,
            stop: false,
        }
    } else {
        ExitPlan {
            hide: false,
            detach: false,
            stop: true,
        }
    }
}

/// Menu width budget for one explanation row, in columns of the menu font.
const HINT_COLUMNS: usize = 56;

/// Split an explanation into menu-sized rows. An explicit `\n` starts a new
/// row; otherwise breaks prefer `；`/`;` and fall back to a hard column break.
/// CJK and other non-ASCII characters count as two columns, matching the
/// proportional menu font.
fn wrap_hint(text: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut columns = 0usize;
    for ch in text.chars() {
        if matches!(ch, '\n' | '\r') {
            let trimmed = row.trim();
            if !trimmed.is_empty() {
                rows.push(trimmed.to_string());
            }
            row.clear();
            columns = 0;
            continue;
        }
        let width = if ch.is_ascii() { 1 } else { 2 };
        if columns + width > HINT_COLUMNS && !row.is_empty() {
            rows.push(row.trim_end().to_string());
            row.clear();
            columns = 0;
        }
        row.push(ch);
        columns += width;
        if matches!(ch, '；' | ';') {
            rows.push(row.trim().to_string());
            row.clear();
            columns = 0;
        }
    }
    let last = row.trim();
    if !last.is_empty() {
        rows.push(last.to_string());
    }
    rows
}

#[cfg(test)]
mod tests {
    use crate::state::ServerState;

    use super::*;

    #[test]
    fn the_exit_submenu_offers_only_actions_the_state_allows() {
        let owned = exit_plan(ServerState::Running);
        assert!(owned.hide && owned.stop && !owned.detach);
        assert_eq!(exit_plan(ServerState::Starting), owned);
        assert_eq!(exit_plan(ServerState::Restarting), owned);

        let external = exit_plan(ServerState::External);
        assert!(external.detach && !external.hide && !external.stop);
        assert_eq!(exit_plan(ServerState::Unmanaged), external);

        let idle = exit_plan(ServerState::Stopped);
        assert!(idle.stop && !idle.hide && !idle.detach);
        assert_eq!(exit_plan(ServerState::Failed), idle);
    }

    #[test]
    fn explanations_break_on_semicolons_then_by_width() {
        assert_eq!(wrap_hint("one; two;"), vec!["one;", "two;"]);

        let ascii = "x".repeat(2 * HINT_COLUMNS);
        let rows = wrap_hint(&ascii);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.len() <= HINT_COLUMNS));
        assert_eq!(rows.concat(), ascii);

        let cjk = "汉".repeat(HINT_COLUMNS);
        let rows = wrap_hint(&cjk);
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|row| row.chars().count() <= HINT_COLUMNS / 2)
        );
        assert_eq!(rows.concat(), cjk);
    }

    #[test]
    fn an_explicit_newline_starts_a_new_row() {
        // `err_spawn_failed` puts a blank line between the cause and the fix,
        // and a menu item must not carry that newline itself.
        assert_eq!(
            wrap_hint("cannot start dsh\n\ncheck dsh.command"),
            vec!["cannot start dsh", "check dsh.command"]
        );
        assert!(wrap_hint("a\r\nb").iter().all(|row| !row.contains('\n')));
        assert!(wrap_hint("\n\n").is_empty());
    }
}
