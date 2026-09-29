// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Err(err) = tauri_app_lib::run_with_cli_args(&args) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
