use funding_storage::{AccountCheck, ProfileError, ProfileStore};
use rusqlite::Connection;
use tempfile::tempdir;

#[tokio::test]
async fn persists_one_account_per_venue_and_its_last_check() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("paper").join("accounts.sqlite3");
    let store = ProfileStore::open(path.clone()).await.unwrap();
    assert!(store.accounts().await.unwrap().is_empty());

    let mut bybit = store
        .create_account("bybit".into(), "testnet".into())
        .await
        .unwrap();
    let okx = store
        .create_account("okx".into(), "demo".into())
        .await
        .unwrap();
    assert_ne!(bybit.secret_ref, okx.secret_ref);
    let check = AccountCheck {
        code: "wrongEnvironment".into(),
        checked_at_ms: 1_795_320_000_000,
    };
    store
        .set_account_check("bybit".into(), Some(check.clone()))
        .await
        .unwrap();
    bybit.check = Some(check);
    store.shutdown().await.unwrap();

    let reopened = ProfileStore::open(path).await.unwrap();
    assert_eq!(
        reopened.accounts().await.unwrap(),
        [bybit.clone(), okx.clone()]
    );
    reopened
        .set_account_check("bybit".into(), None)
        .await
        .unwrap();
    bybit.check = None;
    assert_eq!(reopened.accounts().await.unwrap(), [bybit, okx]);
    reopened.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejected_changes_keep_the_existing_accounts() {
    let dir = tempdir().unwrap();
    let store = ProfileStore::open(dir.path().join("accounts.sqlite3"))
        .await
        .unwrap();
    let account = store
        .create_account("okx".into(), "demo".into())
        .await
        .unwrap();
    assert_eq!(
        store.create_account("okx".into(), "demo".into()).await,
        Err(ProfileError::DuplicateAccount),
    );
    assert_eq!(
        store.create_account("okx".into(), "testnet".into()).await,
        Err(ProfileError::InvalidEnvironment),
    );
    assert_eq!(
        store.create_account("bybit".into(), "live".into()).await,
        Err(ProfileError::InvalidEnvironment),
    );
    assert_eq!(
        store
            .reconfigure_account("bybit".into(), "demo".into())
            .await,
        Err(ProfileError::AccountNotFound),
    );
    assert_eq!(
        store
            .reconfigure_account("okx".into(), "testnet".into())
            .await,
        Err(ProfileError::InvalidEnvironment),
    );
    assert_eq!(
        store
            .set_account_check(
                "okx".into(),
                Some(AccountCheck {
                    code: "unexpected".into(),
                    checked_at_ms: 1_795_320_000_000,
                }),
            )
            .await,
        Err(ProfileError::AccountWrite),
    );
    assert_eq!(
        store.set_account_check("bybit".into(), None).await,
        Err(ProfileError::AccountNotFound),
    );
    assert_eq!(store.accounts().await.unwrap(), [account]);
    store.shutdown().await.unwrap();
}

#[tokio::test]
async fn concurrent_opens_and_creates_keep_one_account_for_the_venue() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("accounts.sqlite3");
    let (first, second) = tokio::join!(ProfileStore::open(path.clone()), ProfileStore::open(path),);
    let first = first.unwrap();
    let second = second.unwrap();
    let (a, b) = tokio::join!(
        first.create_account("bybit".into(), "demo".into()),
        second.create_account("bybit".into(), "testnet".into()),
    );
    let (chosen, rejected) = if a.is_ok() { (a, b) } else { (b, a) };
    assert_eq!(rejected, Err(ProfileError::DuplicateAccount));
    let accounts = first.accounts().await.unwrap();
    assert_eq!(accounts, [chosen.unwrap()]);
    assert_eq!(second.accounts().await.unwrap(), accounts);
    first.shutdown().await.unwrap();
    second.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_real_environment_change_discards_check_and_never_reuses_an_old_reference() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("accounts.sqlite3");
    let store = ProfileStore::open(path.clone()).await.unwrap();
    let mut demo = store
        .create_account("bybit".into(), "demo".into())
        .await
        .unwrap();
    let check = AccountCheck {
        code: "connected".into(),
        checked_at_ms: 1_795_320_000_000,
    };
    store
        .set_account_check("bybit".into(), Some(check.clone()))
        .await
        .unwrap();
    demo.check = Some(check);
    let same = store
        .reconfigure_account("bybit".into(), "demo".into())
        .await
        .unwrap();
    assert_eq!(same, demo);
    let testnet = store
        .reconfigure_account("bybit".into(), "testnet".into())
        .await
        .unwrap();
    assert_eq!(testnet.venue, demo.venue);
    assert_eq!(testnet.environment, "testnet");
    assert_ne!(testnet.secret_ref, demo.secret_ref);
    assert!(testnet.check.is_none());
    let back = store
        .reconfigure_account("bybit".into(), "demo".into())
        .await
        .unwrap();
    assert_ne!(back.secret_ref, demo.secret_ref);
    assert_ne!(back.secret_ref, testnet.secret_ref);
    store.shutdown().await.unwrap();

    let reopened = ProfileStore::open(path).await.unwrap();
    assert_eq!(reopened.accounts().await.unwrap(), [back]);
    reopened.shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_environment_write_preserves_the_reference_environment_and_check() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("accounts.sqlite3");
    let store = ProfileStore::open(path.clone()).await.unwrap();
    let mut demo = store
        .create_account("bybit".into(), "demo".into())
        .await
        .unwrap();
    let check = AccountCheck {
        code: "connected".into(),
        checked_at_ms: 1_795_320_000_000,
    };
    store
        .set_account_check("bybit".into(), Some(check.clone()))
        .await
        .unwrap();
    demo.check = Some(check);

    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_write BEFORE UPDATE ON exchange_accounts
             BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )
        .unwrap();
    assert_eq!(
        store
            .reconfigure_account("bybit".into(), "testnet".into())
            .await,
        Err(ProfileError::AccountWrite),
    );
    assert_eq!(store.accounts().await.unwrap(), [demo.clone()]);
    store.shutdown().await.unwrap();
    let reopened = ProfileStore::open(path).await.unwrap();
    assert_eq!(reopened.accounts().await.unwrap(), [demo]);
    reopened.shutdown().await.unwrap();
}
