#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod calculator;
mod market;

use std::{env, path::PathBuf};

use funding_core::TradingMode;
use funding_storage::{ProfileError, ProfileStore};
use tauri::{AppHandle, Manager, RunEvent, async_runtime};

enum Session {
    Unopened,
    Ready(ProfileStore),
    Closed,
}

type DesktopProfile = async_runtime::Mutex<Session>;

fn data_directory(app: &AppHandle) -> Result<PathBuf, ProfileError> {
    match env::var_os("FUNDING_TERMINAL_DATA_DIR") {
        Some(dir) => {
            let path = PathBuf::from(dir);
            if !path.is_absolute() {
                return Err(ProfileError::Open);
            }
            #[cfg(windows)]
            {
                use std::path::{Component, Prefix};
                let Some(Component::Prefix(prefix)) = path.components().next() else {
                    return Err(ProfileError::Open);
                };
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
                    return Err(ProfileError::Open);
                }
            }
            Ok(path)
        }
        None => app
            .path()
            .app_local_data_dir()
            .map_err(|_| ProfileError::Open),
    }
}

#[tauri::command]
fn trading_mode() -> &'static str {
    TradingMode::default().as_str()
}

fn main() {
    tauri::Builder::default()
        .manage(DesktopProfile::new(Session::Unopened))
        .manage(accounts::AccountOperations::default())
        .manage(calculator::CalculatorCache::default())
        .manage(market::MarketCache::default())
        .invoke_handler(tauri::generate_handler![
            trading_mode,
            market::hookscreener_key_configured,
            market::save_hookscreener_key,
            market::refresh_funding,
            market::funding_snapshot,
            market::refresh_exchange_catalog,
            calculator::open_trade_calculator,
            calculator::calculate_trade,
            accounts::exchange_accounts,
            accounts::create_exchange_account,
            accounts::reconfigure_exchange_account,
            accounts::save_exchange_credentials,
            accounts::verify_exchange_credentials,
            accounts::check_exchange_account,
            accounts::disconnect_exchange_account
        ])
        .build(tauri::generate_context!())
        .expect("failed to build Funding Terminal")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                let state = app.state::<DesktopProfile>();
                async_runtime::block_on(async {
                    let mut session = state.lock().await;
                    if let Session::Ready(store) = std::mem::replace(&mut *session, Session::Closed)
                        && let Err(error) = store.shutdown().await
                    {
                        eprintln!("{error}");
                    }
                });
            }
        });
}
