use super::ProfileError;
use funding_core::UtcInstant;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountCheck {
    pub code: String,
    pub checked_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountProfile {
    pub venue: String,
    pub environment: String,
    pub secret_ref: String,
    pub check: Option<AccountCheck>,
}

pub(super) fn list(conn: &Connection) -> Result<Vec<AccountProfile>, ProfileError> {
    let mut query = conn
        .prepare(
            "SELECT venue, environment, secret_ref, check_code, checked_at_ms
             FROM exchange_accounts ORDER BY venue",
        )
        .map_err(|_| ProfileError::AccountRead)?;
    query
        .query_map([], account_row)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|_| ProfileError::AccountRead)
}

pub(super) fn create(
    conn: &mut Connection,
    venue: &str,
    environment: &str,
) -> Result<AccountProfile, ProfileError> {
    if !valid_route(venue, environment) {
        return Err(ProfileError::InvalidEnvironment);
    }

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| ProfileError::AccountWrite)?;
    let profile = tx
        .query_row(
            "INSERT INTO exchange_accounts (venue, environment) VALUES (?1, ?2)
             ON CONFLICT(venue) DO NOTHING
             RETURNING venue, environment, secret_ref, check_code, checked_at_ms",
            params![venue, environment],
            account_row,
        )
        .optional()
        .map_err(|_| ProfileError::AccountWrite)?
        .ok_or(ProfileError::DuplicateAccount)?;
    tx.commit().map_err(|_| ProfileError::AccountWrite)?;
    Ok(profile)
}

pub(super) fn reconfigure(
    conn: &mut Connection,
    venue: &str,
    environment: &str,
) -> Result<AccountProfile, ProfileError> {
    if !valid_route(venue, environment) {
        return Err(ProfileError::InvalidEnvironment);
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| ProfileError::AccountWrite)?;
    let profile = tx
        .query_row(
            "SELECT venue, environment, secret_ref, check_code, checked_at_ms
             FROM exchange_accounts WHERE venue = ?1",
            [venue],
            account_row,
        )
        .optional()
        .map_err(|_| ProfileError::AccountRead)?
        .ok_or(ProfileError::AccountNotFound)?;
    if profile.environment == environment {
        return Ok(profile);
    }
    let profile = tx
        .query_row(
            "UPDATE exchange_accounts
             SET environment = ?2, secret_ref = lower(hex(randomblob(16))),
                 check_code = NULL, checked_at_ms = NULL
             WHERE venue = ?1
             RETURNING venue, environment, secret_ref, check_code, checked_at_ms",
            params![venue, environment],
            account_row,
        )
        .map_err(|_| ProfileError::AccountWrite)?;
    tx.commit().map_err(|_| ProfileError::AccountWrite)?;
    Ok(profile)
}

pub(super) fn save_check(
    conn: &Connection,
    venue: &str,
    check: Option<&AccountCheck>,
) -> Result<(), ProfileError> {
    if check.is_some_and(|value| !valid_check(value)) {
        return Err(ProfileError::AccountWrite);
    }
    let changed = conn
        .execute(
            "UPDATE exchange_accounts SET check_code = ?2, checked_at_ms = ?3 WHERE venue = ?1",
            params![
                venue,
                check.map(|value| &value.code),
                check.map(|value| value.checked_at_ms)
            ],
        )
        .map_err(|_| ProfileError::AccountWrite)?;
    if changed != 1 {
        return Err(ProfileError::AccountNotFound);
    }
    Ok(())
}

fn account_row(row: &Row<'_>) -> rusqlite::Result<AccountProfile> {
    let check = match (row.get(3)?, row.get(4)?) {
        (Some(code), Some(checked_at_ms)) => {
            let check = AccountCheck {
                code,
                checked_at_ms,
            };
            if !valid_check(&check) {
                return Err(rusqlite::Error::InvalidQuery);
            }
            Some(check)
        }
        (None, None) => None,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let profile = AccountProfile {
        venue: row.get(0)?,
        environment: row.get(1)?,
        secret_ref: row.get(2)?,
        check,
    };
    if !valid_route(&profile.venue, &profile.environment) || !valid_token(&profile.secret_ref) {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(profile)
}

fn valid_check(check: &AccountCheck) -> bool {
    matches!(
        check.code.as_str(),
        "connected"
            | "restricted"
            | "rejected"
            | "wrongEnvironment"
            | "ipRestricted"
            | "clock"
            | "rateLimited"
            | "unavailable"
            | "invalidResponse"
    ) && UtcInstant::from_timestamp_millis(check.checked_at_ms).is_some()
}

fn valid_token(token: &str) -> bool {
    token.len() == 32
        && token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_route(venue: &str, environment: &str) -> bool {
    matches!(
        (venue, environment),
        ("bybit", "demo" | "testnet") | ("okx", "demo")
    )
}
