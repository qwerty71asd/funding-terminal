use std::{fs::OpenOptions, time::SystemTime};

use funding_core::UtcInstant;
use funding_exchanges::{self as exchanges, Credentials, Environment, Route, Venue};
use funding_storage::{AccountCheck, AccountProfile, ProfileError, ProfileStore};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, async_runtime};

use super::{DesktopProfile, Session};

/// Keep credential changes and checks ordered across all commands from the window.
#[derive(Default)]
pub(super) struct AccountOperations(async_runtime::Mutex<()>);

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum CredentialStatus {
    Missing,
    Configured,
    Unavailable,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccountView {
    venue: String,
    environment: String,
    credential_status: CredentialStatus,
    check_status: Option<String>,
    checked_at_ms: Option<i64>,
}

impl AccountView {
    fn new(profile: AccountProfile, credential_status: CredentialStatus) -> Self {
        let check = profile
            .check
            .filter(|_| credential_status == CredentialStatus::Configured);
        Self {
            venue: profile.venue,
            environment: profile.environment,
            credential_status,
            checked_at_ms: check.as_ref().map(|check| check.checked_at_ms),
            check_status: check.map(|check| check.code),
        }
    }
}

const PROFILE_CHANGED: &str = "Среда аккаунта изменилась. Перезагрузите список аккаунтов.";
const STORE_UNAVAILABLE: &str = "Не удалось обратиться к хранилищу учётных данных Windows.";

async fn lock_profile_accounts(app: &AppHandle) -> Result<std::fs::File, String> {
    let path = super::data_directory(app)
        .map_err(|error| error.to_string())?
        .join("paper")
        .join("accounts.lock");
    async_runtime::spawn_blocking(move || {
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|_| ProfileError::Open.to_string())?;
        // Another terminal process may have opened the same Paper profile.
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                "Биржевые аккаунты заняты в другом окне. Повторите попытку.".to_owned()
            }
            std::fs::TryLockError::Error(_) => ProfileError::Open.to_string(),
        })?;
        Ok(lock)
    })
    .await
    .map_err(|_| ProfileError::Stopped.to_string())?
}

fn route(venue: &str, environment: &str) -> Result<Route, String> {
    let venue = match venue {
        "bybit" => Venue::Bybit,
        "okx" => Venue::Okx,
        _ => return Err("Биржа не поддерживается.".to_owned()),
    };
    let environment = match environment {
        "demo" => Environment::Demo,
        "testnet" => Environment::Testnet,
        _ => return Err("Среда биржи не поддерживается.".to_owned()),
    };
    Route::new(venue, environment).map_err(|error| error.to_string())
}

fn account_store(session: &Session) -> Result<&ProfileStore, String> {
    match session {
        Session::Ready(store) => Ok(store),
        _ => Err(ProfileError::Stopped.to_string()),
    }
}

async fn profiles(store: &ProfileStore) -> Result<Vec<AccountProfile>, String> {
    store.accounts().await.map_err(|error| error.to_string())
}

async fn account(store: &ProfileStore, venue: &str) -> Result<AccountProfile, String> {
    profiles(store)
        .await?
        .into_iter()
        .find(|account| account.venue == venue)
        .ok_or_else(|| ProfileError::AccountNotFound.to_string())
}

fn credential_route(profile: &AccountProfile, expected_environment: &str) -> Result<Route, String> {
    if profile.environment != expected_environment {
        return Err(PROFILE_CHANGED.to_owned());
    }
    route(&profile.venue, &profile.environment)
}

async fn list_views(store: &ProfileStore) -> Result<Vec<AccountView>, String> {
    let accounts = profiles(store).await?;
    async_runtime::spawn_blocking(move || {
        accounts
            .into_iter()
            .map(|profile| {
                let status =
                    match route(&profile.venue, &profile.environment)
                        .ok()
                        .and_then(|route| {
                            exchanges::credentials_present(route, &profile.secret_ref).ok()
                        }) {
                        Some(true) => CredentialStatus::Configured,
                        Some(false) => CredentialStatus::Missing,
                        None => CredentialStatus::Unavailable,
                    };
                AccountView::new(profile, status)
            })
            .collect()
    })
    .await
    .map_err(|_| STORE_UNAVAILABLE.to_owned())
}

pub(super) async fn enabled_venues(
    app: &AppHandle,
    state: &DesktopProfile,
    operations: &AccountOperations,
) -> Vec<Venue> {
    let _operation = operations.0.lock().await;
    let session = state.lock().await;
    let Ok(store) = account_store(&session) else {
        return Vec::new();
    };
    let Ok(_process_lock) = lock_profile_accounts(app).await else {
        return Vec::new();
    };
    let Ok(accounts) = list_views(store).await else {
        return Vec::new();
    };
    accounts
        .into_iter()
        .filter(|profile| profile.credential_status == CredentialStatus::Configured)
        .filter_map(|profile| match profile.venue.as_str() {
            "bybit" => Some(Venue::Bybit),
            "okx" => Some(Venue::Okx),
            _ => None,
        })
        .collect()
}

pub(super) async fn calculator_accounts(
    app: &AppHandle,
    state: &DesktopProfile,
    operations: &AccountOperations,
    legs: [(&str, &str); 2],
) -> Result<[(String, Result<exchanges::AccountSnapshot, exchanges::Error>); 2], String> {
    let _operation = operations.0.lock().await;
    let (_process_lock, accounts) = {
        let session = state.lock().await;
        let store = account_store(&session)?;
        let lock = lock_profile_accounts(app).await?;
        (lock, profiles(store).await?)
    };
    let accounts = &accounts;
    let read = |(venue, instrument)| async move {
        let profile = accounts
            .iter()
            .find(|profile| profile.venue == venue)
            .ok_or(exchanges::Error::CredentialMissing);
        let profile = match profile {
            Ok(profile) => profile,
            Err(error) => return (String::new(), Err(error)),
        };
        let snapshot = match route(&profile.venue, &profile.environment) {
            Ok(route) => exchanges::account_snapshot(route, &profile.secret_ref, instrument).await,
            Err(_) => Err(exchanges::Error::WrongEnvironment),
        };
        (profile.environment.clone(), snapshot)
    };
    let (long, short) = tokio::join!(read(legs[0]), read(legs[1]));
    Ok([long, short])
}

#[tauri::command]
pub(super) async fn exchange_accounts(
    app: AppHandle,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
) -> Result<Vec<AccountView>, String> {
    let _operation = operations.0.lock().await;
    let mut session = state.lock().await;
    if matches!(*session, Session::Unopened) {
        let path = super::data_directory(&app)
            .map_err(|error| error.to_string())?
            .join("paper")
            .join("accounts.sqlite3");
        let store = ProfileStore::open(path)
            .await
            .map_err(|error| error.to_string())?;
        *session = Session::Ready(store);
    }
    let store = account_store(&session)?;
    let _process_lock = lock_profile_accounts(&app).await?;
    list_views(store).await
}

#[tauri::command]
pub(super) async fn create_exchange_account(
    app: AppHandle,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
    venue: String,
    environment: String,
) -> Result<Vec<AccountView>, String> {
    route(&venue, &environment)?;
    let _operation = operations.0.lock().await;
    let session = state.lock().await;
    let store = account_store(&session)?;
    let _process_lock = lock_profile_accounts(&app).await?;
    store
        .create_account(venue, environment)
        .await
        .map_err(|error| error.to_string())?;
    list_views(store).await
}

#[tauri::command]
pub(super) async fn reconfigure_exchange_account(
    app: AppHandle,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
    venue: String,
    environment: String,
) -> Result<Vec<AccountView>, String> {
    if venue != "bybit" {
        return Err("Смена среды доступна для Bybit.".to_owned());
    }
    route(&venue, &environment)?;
    let _operation = operations.0.lock().await;
    let session = state.lock().await;
    let store = account_store(&session)?;
    let _process_lock = lock_profile_accounts(&app).await?;
    let profile = account(store, &venue).await?;
    let previous_route = route(&profile.venue, &profile.environment)?;
    let configured = async_runtime::spawn_blocking(move || {
        exchanges::credentials_present(previous_route, &profile.secret_ref)
    })
    .await
    .map_err(|_| STORE_UNAVAILABLE.to_owned())?
    .map_err(|error| error.to_string())?;
    if configured {
        return Err("Сначала отключите ключ аккаунта.".to_owned());
    }
    store
        .reconfigure_account(venue, environment)
        .await
        .map_err(|error| error.to_string())?;
    list_views(store).await
}

#[tauri::command]
pub(super) async fn save_exchange_credentials(
    app: AppHandle,
    venue: String,
    environment: String,
    key: String,
    secret: String,
    passphrase: Option<String>,
) -> Result<Vec<AccountView>, String> {
    let credentials = Credentials::new(key, secret, passphrase);
    let operations = app.state::<AccountOperations>();
    let state = app.state::<DesktopProfile>();
    let _operation = operations.0.lock().await;
    let session = state.lock().await;
    let store = account_store(&session)?;
    let _process_lock = lock_profile_accounts(&app).await?;
    let profile = account(store, &venue).await?;
    let route = credential_route(&profile, &environment)?;
    credentials
        .validate_for(route)
        .map_err(|error| error.to_string())?;
    clear_check(store, venue).await?;
    async_runtime::spawn_blocking(move || {
        exchanges::save_credentials(route, &profile.secret_ref, credentials)
    })
    .await
    .map_err(|_| STORE_UNAVAILABLE.to_owned())?
    .map_err(|error| error.to_string())?;
    list_views(store).await
}

#[tauri::command]
pub(super) async fn verify_exchange_credentials(
    app: AppHandle,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
    venue: String,
    environment: String,
) -> Result<Vec<AccountView>, String> {
    let _operation = operations.0.lock().await;
    let session = state.lock().await;
    let store = account_store(&session)?;
    let _process_lock = lock_profile_accounts(&app).await?;
    let profile = account(store, &venue).await?;
    let route = credential_route(&profile, &environment)?;
    let result = async_runtime::spawn_blocking(move || {
        exchanges::verify_credentials(route, &profile.secret_ref)
    })
    .await
    .map_err(|_| STORE_UNAVAILABLE.to_owned())?;
    if let Err(error) = result {
        if matches!(
            error,
            exchanges::Error::CredentialMissing | exchanges::Error::InvalidCredentials
        ) {
            clear_check(store, venue).await?;
        }
        return Err(error.to_string());
    }
    list_views(store).await
}

#[tauri::command]
pub(super) async fn disconnect_exchange_account(
    app: AppHandle,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
    venue: String,
    environment: String,
) -> Result<Vec<AccountView>, String> {
    let _operation = operations.0.lock().await;
    let session = state.lock().await;
    let store = account_store(&session)?;
    let _process_lock = lock_profile_accounts(&app).await?;
    let profile = account(store, &venue).await?;
    let route = credential_route(&profile, &environment)?;
    clear_check(store, venue).await?;
    async_runtime::spawn_blocking(move || {
        exchanges::delete_credentials(route, &profile.secret_ref)
    })
    .await
    .map_err(|_| STORE_UNAVAILABLE.to_owned())?
    .map_err(|error| error.to_string())?;
    list_views(store).await
}

#[tauri::command]
pub(super) async fn check_exchange_account(
    app: AppHandle,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
    venue: String,
    environment: String,
) -> Result<Vec<AccountView>, String> {
    let _operation = operations.0.lock().await;
    let _process_lock = lock_profile_accounts(&app).await?;
    let profile = account(account_store(&*state.lock().await)?, &venue).await?;
    let route = credential_route(&profile, &environment)?;
    let code = match exchanges::check_account(route, &profile.secret_ref).await {
        Ok(access) => access.code(),
        Err(error) => match error.code() {
            "restricted" | "rejected" | "wrongEnvironment" | "ipRestricted" | "clock"
            | "rateLimited" | "unavailable" | "invalidResponse" => error.code(),
            _ => return Err(error.to_string()),
        },
    };
    let check = AccountCheck {
        code: code.to_owned(),
        checked_at_ms: UtcInstant::from(SystemTime::now()).timestamp_millis(),
    };
    let session = state.lock().await;
    let store = account_store(&session)?;
    store
        .set_account_check(venue, Some(check))
        .await
        .map_err(|error| error.to_string())?;
    list_views(store).await
}

async fn clear_check(store: &ProfileStore, venue: String) -> Result<(), String> {
    store
        .set_account_check(venue, None)
        .await
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_exclude_credential_refs_and_hide_checks_when_credential_is_gone() {
        let marker = "private-credential-reference";
        let profile = AccountProfile {
            venue: "bybit".to_owned(),
            environment: "demo".to_owned(),
            secret_ref: marker.to_owned(),
            check: Some(AccountCheck {
                code: "connected".to_owned(),
                checked_at_ms: 1000,
            }),
        };
        let connected = serde_json::to_value(AccountView::new(
            profile.clone(),
            CredentialStatus::Configured,
        ))
        .unwrap();
        assert_eq!(connected["checkStatus"], "connected");
        assert!(!connected.to_string().contains(marker));
        let missing =
            serde_json::to_value(AccountView::new(profile, CredentialStatus::Missing)).unwrap();
        assert_eq!(missing["credentialStatus"], "missing");
        assert!(missing["checkedAtMs"].is_null());
        assert!(missing["checkStatus"].is_null());
    }
}
