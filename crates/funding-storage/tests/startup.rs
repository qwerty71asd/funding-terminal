use funding_storage::{ProfileError, ProfileStore};
use rusqlite::Connection;
use tempfile::tempdir;

#[tokio::test]
async fn establishes_only_the_accounts_schema() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paper").join("accounts.sqlite3");
    let store = ProfileStore::open(path.clone()).await.unwrap();
    assert!(store.accounts().await.unwrap().is_empty());
    store.shutdown().await.unwrap();

    let db = Connection::open(path).unwrap();
    let (version, application_id, count): (i32, i32, i32) = db
        .query_row(
            "SELECT user_version, application_id,
                    (SELECT count(*) FROM sqlite_schema WHERE type = 'table')
               FROM pragma_user_version, pragma_application_id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (version, application_id, count),
        (1, i32::from_be_bytes(*b"FTAC"), 1)
    );
    let columns: String = db
        .query_row(
            "SELECT group_concat(name) FROM pragma_table_info('exchange_accounts')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        columns,
        "venue,environment,secret_ref,check_code,checked_at_ms"
    );
}

#[tokio::test]
async fn leaves_corrupt_files_intact_and_reports_an_unusable_path() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("existing-file");
    let original = b"These bytes must survive an unsuccessful startup.";
    std::fs::write(&path, original).unwrap();
    assert!(matches!(
        ProfileStore::open(path.clone()).await,
        Err(ProfileError::InvalidSchema),
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(matches!(
        ProfileStore::open(path.join("accounts.sqlite3")).await,
        Err(ProfileError::Open),
    ));
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[tokio::test]
async fn refuses_newer_accounts_schema_without_replacing_data() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("accounts.sqlite3");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE future_data (payload TEXT NOT NULL);
             INSERT INTO future_data VALUES ('future account');
             PRAGMA application_id = 0x46544143;
             PRAGMA user_version = 17;",
        )
        .unwrap();
    }
    assert!(matches!(
        ProfileStore::open(path.clone()).await,
        Err(ProfileError::NewerSchema),
    ));

    let db = Connection::open(path).unwrap();
    let (version, payload): (i64, String) = db
        .query_row(
            "SELECT user_version, payload FROM pragma_user_version, future_data",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 17);
    assert_eq!(payload, "future account");
}

#[tokio::test]
async fn refuses_unknown_schema_identifiers_and_nonempty_unversioned_database() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("accounts.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute("CREATE TABLE preexisting (value TEXT)", [])
        .unwrap();

    for (application_id, version) in [(0, 0), (75, 1)] {
        db.pragma_update(None, "application_id", application_id)
            .unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
        assert!(matches!(
            ProfileStore::open(path.clone()).await,
            Err(ProfileError::InvalidSchema),
        ));
        let state: (i64, i64, String) = db
            .query_row(
                "SELECT application_id, user_version, group_concat(name)
                   FROM pragma_application_id, pragma_user_version, sqlite_schema",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            state,
            (application_id, version, String::from("preexisting"))
        );
    }
}
