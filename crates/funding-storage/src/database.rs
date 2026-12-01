use super::{accounts, ProfileError};
use rusqlite::{Connection, ErrorCode, Transaction, TransactionBehavior};
use std::{fs, path::Path};

const SCHEMA_VERSION: i32 = 1;
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"FTAC");

pub(super) fn open(path: &Path) -> Result<Connection, ProfileError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| ProfileError::Open)?;
    }
    let mut conn = Connection::open(path).map_err(open_error)?;
    let transaction = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(open_error)?;
    let version: i32 = transaction
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(open_error)?;
    let application_id: i32 = transaction
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .map_err(open_error)?;
    match (application_id, version) {
        (0, 0) => {
            let occupied: bool = transaction
                .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_schema)", [], |row| {
                    row.get(0)
                })
                .map_err(open_error)?;
            if occupied {
                return Err(ProfileError::InvalidSchema);
            }
            initialize(&transaction).map_err(open_error)?;
        }
        (APPLICATION_ID, SCHEMA_VERSION) => {}
        (APPLICATION_ID, version) if version > SCHEMA_VERSION => {
            return Err(ProfileError::NewerSchema);
        }
        _ => return Err(ProfileError::InvalidSchema),
    }
    accounts::list(&transaction).map_err(|_| ProfileError::InvalidSchema)?;
    transaction.commit().map_err(open_error)?;
    Ok(conn)
}

fn initialize(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE exchange_accounts (
            venue TEXT PRIMARY KEY,
            environment TEXT NOT NULL,
            secret_ref TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16))))
                CHECK (length(secret_ref) = 32 AND secret_ref NOT GLOB '*[^0-9a-f]*'),
            check_code TEXT,
            checked_at_ms INTEGER,
            CHECK ((venue = 'bybit' AND environment IN ('demo', 'testnet'))
                OR (venue = 'okx' AND environment = 'demo')),
            CHECK ((check_code IS NULL) = (checked_at_ms IS NULL))
        ) STRICT;",
    )?;
    tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)
}

fn open_error(error: rusqlite::Error) -> ProfileError {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => ProfileError::InvalidSchema,
        _ => ProfileError::Open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_startup_leaves_no_schema_version_or_tables() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("accounts.sqlite3");
        let mut conn = Connection::open(&path).unwrap();
        {
            let transaction = conn.transaction().unwrap();
            initialize(&transaction).unwrap();
            // Dropping before commit models an interrupted initialization.
        }
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let application_id: i32 = conn
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .unwrap();
        let table_count: i32 = conn
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
            .unwrap();
        assert_eq!((version, application_id, table_count), (0, 0, 0));
        drop(conn);
        let reopened = open(&path).unwrap();
        assert!(accounts::list(&reopened).unwrap().is_empty());
    }
}
