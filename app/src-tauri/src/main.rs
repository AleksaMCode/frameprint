//! `frameprint`: the desktop app.

// No console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    match frameprint_app::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            log::error!("the app could not start: {err}");
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
