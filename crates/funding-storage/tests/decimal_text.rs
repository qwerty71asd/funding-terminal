use funding_core::UsdtAmount;
use rusqlite::Connection;
use tempfile::tempdir;

#[test]
fn sqlite_text_round_trip_preserves_decimal_boundaries_after_reopening() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("amounts.sqlite3");
    let examples = [
        "-79228162514264337593543950335",
        "79228162514264337593543950335",
        "-0.0000000000000000000000000001",
        "0.1234567890123456789012345678",
        "0",
    ];
    {
        let db = Connection::open(&path).unwrap();
        db.execute("CREATE TABLE amounts (value TEXT NOT NULL)", [])
            .unwrap();
        for example in examples {
            let amount: UsdtAmount = example.parse().unwrap();
            db.execute("INSERT INTO amounts VALUES (?)", [amount.to_string()])
                .unwrap();
        }
    }

    let db = Connection::open(path).unwrap();
    let mut query = db
        .prepare("SELECT value FROM amounts ORDER BY rowid")
        .unwrap();
    let mut rows = query.query([]).unwrap();
    for example in examples {
        let stored: String = rows.next().unwrap().unwrap().get(0).unwrap();
        let decoded: UsdtAmount = stored.parse().unwrap();
        assert_eq!(decoded.to_string(), example);
    }
    assert!(rows.next().unwrap().is_none());
}
