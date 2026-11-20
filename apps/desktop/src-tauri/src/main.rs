#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use funding_core::TradingMode;

#[tauri::command]
fn trading_mode() -> &'static str {
    TradingMode::default().as_str()
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![trading_mode])
        .run(tauri::generate_context!())
        .expect("failed to run Funding Terminal");
}
