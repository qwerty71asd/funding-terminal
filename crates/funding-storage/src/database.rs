use super::{validated_name, Profile, ProfileError};
use funding_core::UtcInstant;
use rusqlite::{params, Connection, ErrorCode, Transaction, TransactionBehavior};
use std::{fs, path::Path, time::SystemTime};

const SCHEMA_VERSION: i32 = 1;
// SQLite application_id written in the same transaction as the first schema.
const PAPER_APPLICATION_ID: i32 = i32::from_be_bytes(*b"FTPR");

pub(super) fn open(path: &Path) -> Result<Connection, ProfileError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| ProfileError::Open)?;
    }
    let mut conn = Connection::open(path).map_err(|_| ProfileError::Open)?;
    let transaction = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(open_error)?;
    let version: i32 = transaction
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(open_error)?;
    if version > SCHEMA_VERSION {
        return Err(ProfileError::NewerSchema);
    }
    let application_id: i32 = transaction
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .map_err(open_error)?;
    match version {
        0 if application_id == 0 => {
            let occupied: bool = transaction
                .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_schema)", [], |row| {
                    row.get(0)
                })
                .map_err(open_error)?;
            if occupied {
                return Err(ProfileError::InvalidSchema);
            }
            initialize_v1(&transaction).map_err(open_error)?;
        }
        SCHEMA_VERSION if application_id == PAPER_APPLICATION_ID => {}
        _ => return Err(ProfileError::InvalidSchema),
    }
    read_profile(&transaction).map_err(|_| ProfileError::InvalidSchema)?;
    transaction.commit().map_err(open_error)?;
    Ok(conn)
}

fn initialize_v1(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE paper_profile (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 40),
            created_at_utc_ms INTEGER NOT NULL
         ) STRICT;",
    )?;
    let created_at = UtcInstant::from(SystemTime::now());
    tx.execute(
        "INSERT INTO paper_profile(id, name, created_at_utc_ms) VALUES (1, ?1, ?2)",
        params!["Мой профиль", created_at.timestamp_millis()],
    )?;
    tx.pragma_update(None, "application_id", PAPER_APPLICATION_ID)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)
}

fn open_error(error: rusqlite::Error) -> ProfileError {
    match error.sqlite_error_code() {
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => ProfileError::InvalidSchema,
        _ => ProfileError::Open,
    }
}

pub(super) fn read_profile(conn: &Connection) -> Result<Profile, ProfileError> {
    let (name, created_at): (String, i64) = conn
        .query_row(
            "SELECT name, created_at_utc_ms FROM paper_profile WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| ProfileError::Read)?;
    if validated_name(&name) != Ok(name.as_str())
        || UtcInstant::from_timestamp_millis(created_at).is_none()
    {
        return Err(ProfileError::InvalidSchema);
    }
    Ok(Profile { name })
}

pub(super) fn rename(conn: &Connection, name: &str) -> Result<Profile, ProfileError> {
    let changed = conn
        .execute("UPDATE paper_profile SET name = ?1 WHERE id = 1", [name])
        .map_err(|_| ProfileError::Write)?;
    if changed != 1 {
        return Err(ProfileError::Write);
    }
    Ok(Profile {
        name: name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_migration_leaves_no_schema_version_or_partial_tables() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profile.sqlite3");
        {
            let mut conn = Connection::open(&path).unwrap();
            let transaction = conn.transaction().unwrap();
            initialize_v1(&transaction).unwrap();
            // Dropping before commit models an interrupted migration at its final step.
        }
        let conn = Connection::open(&path).unwrap();
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let table_count: i32 = conn
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
            .unwrap();
        assert_eq!((version, table_count), (0, 0));
        drop(conn);
        let reopened = open(&path).unwrap();
        assert_eq!(read_profile(&reopened).unwrap().name, "Мой профиль");
    }
}
