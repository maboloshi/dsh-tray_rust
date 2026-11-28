#![windows_subsystem = "windows"]

//! A native Windows tray for the DeepSeek Harness web service.

mod app;
mod control;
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (settings, config_path, warnings) = settings::load();
    if !args.is_empty() {
        let code = control::run_cli(&settings, &args).unwrap_or(2);
        return ExitCode::from(code as u8);
    }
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
