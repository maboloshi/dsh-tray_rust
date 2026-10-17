#![windows_subsystem = "windows"]

//! A native Windows tray for the DeepSeek Harness web service.

mod app;
mod dsh;
mod i18n;
mod icon;
mod instance;
mod paths;
mod settings;
mod state;
mod win;

use std::process::ExitCode;

fn main() -> ExitCode {
    let (settings, config_path, warnings) = settings::load();
    let lang = i18n::detect(&settings.ui.locale);
    if !instance::acquire(&app::instance_name(&settings)) {
        // P1 forwards this launch to the running tray over the control pipe.
        return ExitCode::SUCCESS;
    }
    match app::run(settings, config_path, warnings, lang) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            win::fatal(&message);
            ExitCode::FAILURE
        }
    }
}
