use funding_storage::{ProfileError, ProfileStore};
use rusqlite::Connection;
use tempfile::tempdir;

#[tokio::test]
async fn creates_profile_and_preserves_the_name_after_shutdown() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paper").join("profile.sqlite3");
    let store = ProfileStore::open(path.clone()).await.unwrap();
    assert_eq!(store.profile().await.unwrap().name, "Мой профиль");

    let saved = store
        .set_profile_name("  Вечерняя сессия  ".into())
        .await
        .unwrap();
    assert_eq!(saved.name, "Вечерняя сессия");
    store.shutdown().await.unwrap();

    let reopened = ProfileStore::open(path.clone()).await.unwrap();
    assert_eq!(reopened.profile().await.unwrap().name, saved.name);
    reopened.shutdown().await.unwrap();

    let db = Connection::open(&path).unwrap();
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 1);
}

#[tokio::test]
async fn unicode_names_count_characters_and_failed_edits_preserve_last_save() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::open(dir.path().join("profile.sqlite3"))
        .await
        .unwrap();
    let forty = "🪙".repeat(40);
    assert_eq!(
        store.set_profile_name(forty.clone()).await.unwrap().name,
        forty
    );
    for invalid in [
        String::new(),
        "  ".into(),
        format!("{forty}я"),
        "две\nстроки".into(),
        "\tПрофиль".into(),
        "имя\0".into(),
    ] {
        assert!(matches!(
            store.set_profile_name(invalid).await,
            Err(ProfileError::InvalidName)
        ));
        assert_eq!(store.profile().await.unwrap().name, forty);
    }
    store.shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_write_is_reported_and_the_saved_name_survives_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("profile.sqlite3");
    let store = ProfileStore::open(path.clone()).await.unwrap();
    store.set_profile_name("Исходный".into()).await.unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_write BEFORE UPDATE ON paper_profile
             BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )
        .unwrap();

    assert!(matches!(
        store.set_profile_name("Новое имя".into()).await,
        Err(ProfileError::Write)
    ));
    assert_eq!(store.profile().await.unwrap().name, "Исходный");
    store.shutdown().await.unwrap();
    let reopened = ProfileStore::open(path).await.unwrap();
    assert_eq!(reopened.profile().await.unwrap().name, "Исходный");
    reopened.shutdown().await.unwrap();
}

#[tokio::test]
async fn concurrent_work_on_one_profile_stays_consistent_across_connections() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("profile.sqlite3");
    let (left, right) = tokio::join!(
        ProfileStore::open(path.clone()),
        ProfileStore::open(path.clone())
    );
    let left = left.unwrap();
    let right = right.unwrap();
    let (a, b) = tokio::join!(
        left.set_profile_name("Первый".into()),
        right.set_profile_name("Второй".into())
    );
    assert_eq!(a.unwrap().name, "Первый");
    assert_eq!(b.unwrap().name, "Второй");
    let last = left.profile().await.unwrap().name;
    assert!(matches!(last.as_str(), "Первый" | "Второй"));
    assert_eq!(right.profile().await.unwrap().name, last);
    left.shutdown().await.unwrap();
    right.shutdown().await.unwrap();

    let reopened = ProfileStore::open(path).await.unwrap();
    assert_eq!(reopened.profile().await.unwrap().name, last);
    reopened.shutdown().await.unwrap();
}

#[tokio::test]
async fn corrupt_files_are_left_intact_and_an_unusable_path_is_reported() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("existing-file");
    let original = b"These bytes must survive an unsuccessful startup.";
    std::fs::write(&path, original).unwrap();
    assert!(ProfileStore::open(path.clone()).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(ProfileStore::open(path.join("profile.sqlite3"))
        .await
        .is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

#[tokio::test]
async fn refuses_newer_schema_without_replacing_existing_content_or_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("profile.sqlite3");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE future_data (payload TEXT NOT NULL);
             INSERT INTO future_data VALUES ('future profile');
             PRAGMA user_version = 17;",
        )
        .unwrap();
    }
    assert!(matches!(
        ProfileStore::open(path.clone()).await,
        Err(ProfileError::NewerSchema)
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
    assert_eq!(payload, "future profile");
}

#[tokio::test]
async fn refuses_a_database_claiming_v1_with_a_missing_profile_table() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("profile.sqlite3");
    ProfileStore::open(path.clone())
        .await
        .unwrap()
        .shutdown()
        .await
        .unwrap();
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "DROP TABLE paper_profile;
             CREATE TABLE original_data (payload TEXT);
             INSERT INTO original_data VALUES ('keep this');",
        )
        .unwrap();
    }
    assert!(matches!(
        ProfileStore::open(path.clone()).await,
        Err(ProfileError::InvalidSchema)
    ));
    let db = Connection::open(path).unwrap();
    let stored: String = db
        .query_row("SELECT payload FROM original_data", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, "keep this");
}

#[tokio::test]
async fn refuses_to_install_the_first_schema_over_an_unrelated_database() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("profile.sqlite3");
    {
        let db = Connection::open(&path).unwrap();
        db.execute("CREATE TABLE preexisting (value TEXT)", [])
            .unwrap();
    }
    assert!(matches!(
        ProfileStore::open(path.clone()).await,
        Err(ProfileError::InvalidSchema)
    ));

    let db = Connection::open(path).unwrap();
    let state: (i64, String) = db
        .query_row(
            "SELECT user_version, group_concat(name) FROM pragma_user_version, sqlite_schema",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(state, (0, String::from("preexisting")));
}
