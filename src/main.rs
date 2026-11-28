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

use std::io::Write;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() -> ExitCode {
    install_panic_log();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (settings, config_path, warnings) = settings::load();
    if !args.is_empty() {
        let code = control::run_cli(&settings, &args).unwrap_or(2);
        return ExitCode::from(code as u8);
    }
    let lang = i18n::detect(&settings.ui.locale);
    if !instance::acquire(&app::instance_name(&settings)) {
        // Another tray owns this DSH home/profile. A second launch must show its
        // icon again instead of exiting silently.
        let _ = control::show_existing(&settings);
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

/// `panic = "abort"` in release means a panic would otherwise disappear without
/// a trace (there is no console), while the Job also takes the service down.
fn install_panic_log() {
    std::panic::set_hook(Box::new(|info| {
        let dir = paths::local_dir().join("logs");
        let _ = std::fs::create_dir_all(&dir);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("tray-crash.log"))
        {
            let _ = writeln!(file, "=== panic at {stamp} ===\n{info}");
        }
    }));
}
