#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod market;

use std::{env, path::PathBuf};

use funding_core::TradingMode;
use funding_storage::{ProfileError, ProfileStore};
use tauri::{AppHandle, Manager, RunEvent, State, async_runtime};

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

#[tauri::command]
async fn profile_name(app: AppHandle, state: State<'_, DesktopProfile>) -> Result<String, String> {
    let mut session = state.lock().await;
    if matches!(*session, Session::Unopened) {
        let path = data_directory(&app)
            .map_err(|error| error.to_string())?
            .join("paper")
            .join("profile.sqlite3");
        let store = ProfileStore::open(path)
            .await
            .map_err(|error| error.to_string())?;
        *session = Session::Ready(store);
    }
    let Session::Ready(store) = &*session else {
        return Err(ProfileError::Stopped.to_string());
    };
    store
        .profile()
        .await
        .map(|p| p.name)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn save_profile_name(
    state: State<'_, DesktopProfile>,
    name: String,
) -> Result<String, String> {
    let session = state.lock().await;
    let Session::Ready(store) = &*session else {
        return Err(ProfileError::Stopped.to_string());
    };
    store
        .set_profile_name(name)
        .await
        .map(|p| p.name)
        .map_err(|error| error.to_string())
}

fn main() {
    tauri::Builder::default()
        .manage(DesktopProfile::new(Session::Unopened))
        .manage(market::MarketCache::default())
        .invoke_handler(tauri::generate_handler![
            trading_mode,
            profile_name,
            save_profile_name,
            market::hookscreener_key_configured,
            market::save_hookscreener_key,
            market::refresh_funding,
            market::funding_snapshot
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
