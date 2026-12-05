// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Some(exit_code) = ccduo_lib::try_handle_cli_browser_open() {
        std::process::exit(exit_code);
    }
    ccduo_lib::run()
}
