#![forbid(unsafe_code)]

mod quota;
mod transport;

use funding_core::market::{parse_funding_snapshot, FundingSnapshot};
use reqwest::header::HeaderValue;
use std::{
    fmt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

pub const CREDENTIAL_TARGET: &str = "FundingTerminal/HookScreener";

/// Only safe, fixed diagnostics reach the UI. Provider bodies, URLs with query
/// strings, OS credential errors and request headers are never forwarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    NoKey,
    CredentialStore,
    InvalidKey,
    AccessDenied,
    QuotaStore,
    Wait { seconds: u64 },
    Timeout,
    Network,
    ServiceUnavailable,
    InvalidResponse,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::NoKey => "Ключ HookScreener не настроен.",
            Self::CredentialStore => "Не удалось открыть Диспетчер учётных данных Windows.",
            Self::InvalidKey => "Проверьте формат и длину ключа HookScreener.",
            Self::AccessDenied => "HookScreener отклонил доступ. Проверьте ключ и его тариф.",
            Self::QuotaStore => "Не удалось проверить лимит запросов в локальном хранилище.",
            Self::Wait { seconds } => return write!(f, "Следующая попытка через {seconds} с."),
            Self::Timeout => "Истекло время ожидания ответа HookScreener.",
            Self::Network => "Не удалось установить соединение с HookScreener.",
            Self::ServiceUnavailable => "HookScreener временно недоступен.",
            Self::InvalidResponse => "Формат или размер ответа HookScreener не поддерживается.",
        };
        f.write_str(message)
    }
}

impl std::error::Error for SourceError {}

#[cfg(windows)]
fn credential() -> Result<keyring::Entry, SourceError> {
    keyring::Entry::new_with_target(CREDENTIAL_TARGET, "FundingTerminal", "HookScreener")
        .map_err(|_| SourceError::CredentialStore)
}

#[cfg(windows)]
pub fn key_configured() -> Result<bool, SourceError> {
    match credential()?.get_attributes() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(_) => Err(SourceError::CredentialStore),
    }
}

#[cfg(windows)]
fn validate_key(key: &str) -> Result<(), SourceError> {
    if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(SourceError::InvalidKey);
    }
    Ok(())
}

#[cfg(windows)]
fn store_key(entry: &keyring::Entry, key: &str) -> Result<(), SourceError> {
    validate_key(key)?;
    entry.set_password(key).map_err(|error| match error {
        keyring::Error::TooLong(_, _) => SourceError::InvalidKey,
        _ => SourceError::CredentialStore,
    })
}

/// Writes to the same named credential that the rates client already reads.
/// Storing a key does not perform authentication or consume a provider request.
#[cfg(windows)]
pub fn save_key(key: String) -> Result<(), SourceError> {
    let key = Zeroizing::new(key);
    store_key(&credential()?, &key)
}

#[cfg(not(windows))]
pub fn save_key(key: String) -> Result<(), SourceError> {
    drop(Zeroizing::new(key));
    Err(SourceError::CredentialStore)
}

#[cfg(windows)]
fn read_key() -> Result<HeaderValue, SourceError> {
    let password = Zeroizing::new(credential()?.get_password().map_err(|e| match e {
        keyring::Error::NoEntry => SourceError::NoKey,
        keyring::Error::BadEncoding(_) => SourceError::InvalidKey,
        _ => SourceError::CredentialStore,
    })?);
    validate_key(&password)?;
    let mut key = HeaderValue::from_str(&password).map_err(|_| SourceError::InvalidKey)?;
    key.set_sensitive(true);
    Ok(key)
}

#[cfg(not(windows))]
pub fn key_configured() -> Result<bool, SourceError> {
    Err(SourceError::CredentialStore)
}

#[cfg(not(windows))]
fn read_key() -> Result<HeaderValue, SourceError> {
    Err(SourceError::CredentialStore)
}

fn unix_millis(time: SystemTime) -> Result<i64, SourceError> {
    let value = time
        .duration_since(UNIX_EPOCH)
        .map_err(|_| SourceError::QuotaStore)?;
    i64::try_from(value.as_millis()).map_err(|_| SourceError::QuotaStore)
}

/// A manual refresh performs at most one HTTP request. The blocking task
/// finishes quota accounting even when the caller closes its window.
pub async fn refresh(quota_db: PathBuf) -> Result<FundingSnapshot, SourceError> {
    tokio::task::spawn_blocking(move || {
        let key = read_key()?;
        let client = transport::client()?;
        let mut quota = quota::Quota::open(&quota_db)?;
        refresh_once(
            &mut quota,
            || unix_millis(SystemTime::now()),
            || transport::fetch(&client, key),
        )
    })
    .await
    .map_err(|_| SourceError::ServiceUnavailable)?
}

fn refresh_once(
    quota: &mut quota::Quota,
    clock: impl FnOnce() -> Result<i64, SourceError>,
    fetch: impl FnOnce() -> Result<transport::Response, SourceError>,
) -> Result<FundingSnapshot, SourceError> {
    let now = quota.reserve(clock)?;
    match fetch()? {
        transport::Response::Rejected(error) => {
            quota.complete(now, 0)?;
            Err(error)
        }
        transport::Response::Deferred { until, seconds } => {
            quota.defer(now, until)?;
            Err(SourceError::Wait { seconds })
        }
        transport::Response::Rates(body) => {
            let snapshot =
                parse_funding_snapshot(&body).map_err(|_| SourceError::InvalidResponse)?;
            let rows = snapshot.rates.len().saturating_add(snapshot.rejected_rows);
            quota.complete(now, rows)?;
            Ok(snapshot)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[cfg(windows)]
    #[test]
    fn invalid_keys_cannot_be_saved_or_used_as_headers() {
        for key in ["", " marker", "marker\n", "a\tb", "a\0b", "ключ"] {
            assert_eq!(validate_key(key), Err(SourceError::InvalidKey));
        }
        assert_eq!(validate_key("qa-key_1+2="), Ok(()));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "uses an isolated entry in the current Windows Credential Manager"]
    fn windows_vault_preserves_and_replaces_existing_key() {
        let unique = tempfile::Builder::new()
            .prefix("funding-qa-")
            .tempdir()
            .unwrap();
        let target = format!(
            "FundingTerminal/Test/{}",
            unique.path().file_name().unwrap().to_str().unwrap()
        );
        let open =
            || keyring::Entry::new_with_target(&target, "FundingTerminal", "HookScreener").unwrap();
        let entry = open();
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
        entry.set_password("synthetic-legacy").unwrap();
        struct Cleanup(keyring::Entry);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = self.0.delete_credential();
            }
        }
        let cleanup = Cleanup(entry);
        assert_eq!(
            store_key(&cleanup.0, "invalid key"),
            Err(SourceError::InvalidKey)
        );
        assert!(open().get_password().unwrap() == "synthetic-legacy");
        store_key(&cleanup.0, "synthetic-replacement").unwrap();
        assert!(open().get_password().unwrap() == "synthetic-replacement");
        cleanup.0.delete_credential().unwrap();
        store_key(&cleanup.0, "synthetic-first-key").unwrap();
        assert!(open().get_password().unwrap() == "synthetic-first-key");
        drop(cleanup);
        assert!(matches!(
            open().get_attributes(),
            Err(keyring::Error::NoEntry)
        ));
    }

    fn valid() -> Result<transport::Response, SourceError> {
        Ok(transport::Response::Rates(
            br#"{"plan":"BASIC","delay_s":900,"data_freshness_ts":1792899930000,"rates":[]}"#
                .to_vec(),
        ))
    }

    #[test]
    fn failures_still_consume_an_attempt_and_recovery_parses_a_new_snapshot() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("quota.sqlite3");
        let mut quota = quota::Quota::open(&path).unwrap();
        assert_eq!(
            refresh_once(&mut quota, || Ok(1_000), || Err(SourceError::Timeout)).unwrap_err(),
            SourceError::Timeout
        );
        drop(quota);
        let mut quota = quota::Quota::open(&path).unwrap();
        assert_eq!(
            refresh_once(&mut quota, || Ok(1_001), || panic!("extra HTTP attempt")).unwrap_err(),
            SourceError::Wait { seconds: 1 }
        );
        let error = refresh_once(
            &mut quota,
            || Ok(2_000),
            || Ok(transport::Response::Rates(b"invalid".to_vec())),
        )
        .unwrap_err();
        assert_eq!(error, SourceError::InvalidResponse);
        let snapshot = refresh_once(&mut quota, || Ok(3_000), valid).unwrap();
        assert_eq!(snapshot.plan, "BASIC");
        assert!(snapshot.rates.is_empty());
    }

    #[test]
    fn explicit_rejections_do_not_consume_rows_but_count_as_requests() {
        let dir = tempdir().unwrap();
        let mut quota = quota::Quota::open(&dir.path().join("quota.sqlite3")).unwrap();
        for i in 0..20 {
            let error = if i % 2 == 0 {
                SourceError::AccessDenied
            } else {
                SourceError::ServiceUnavailable
            };
            assert_eq!(
                refresh_once(
                    &mut quota,
                    || Ok(i * 1_000),
                    || Ok(transport::Response::Rejected(error))
                )
                .unwrap_err(),
                error
            );
        }
        assert!(matches!(
            refresh_once(&mut quota, || Ok(20_000), || panic!("request limit")),
            Err(SourceError::Wait { .. })
        ));
    }

    #[test]
    fn obeys_provider_cooldown_across_restarts() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("quota.sqlite3");
        let mut quota = quota::Quota::open(&path).unwrap();
        let response = transport::Response::Deferred {
            until: 61_000,
            seconds: 60,
        };
        let error = refresh_once(&mut quota, || Ok(1_000), || Ok(response)).unwrap_err();
        assert_eq!(error, SourceError::Wait { seconds: 60 });
        drop(quota);
        let mut quota = quota::Quota::open(&path).unwrap();
        assert_eq!(
            refresh_once(&mut quota, || Ok(60_999), || panic!("HTTP during cooldown")).unwrap_err(),
            SourceError::Wait { seconds: 1 }
        );
        assert!(refresh_once(&mut quota, || Ok(61_000), valid).is_ok());
    }
}
