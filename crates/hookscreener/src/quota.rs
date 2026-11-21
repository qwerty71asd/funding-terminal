use crate::SourceError;
use rusqlite::{params, Connection, TransactionBehavior};
use std::{fs, path::Path};

pub(super) const DAY_MS: i64 = 86_400_000;
const DAILY_REQUESTS: i64 = 20;
const DAILY_ROWS: i64 = 2_000;
// BASIC covers 50 coins and 9 venues. Reserve the whole potential snapshot
// until its size is known. Ambiguous or interrupted attempts retain the reservation.
const RESERVED_ROWS: i64 = 50 * 9;

pub(super) struct Quota(Connection);

impl Quota {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|_| SourceError::QuotaStore)?;
        }
        let conn = Connection::open(path).map_err(|_| SourceError::QuotaStore)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS hookscreener_call(
                 at_ms INTEGER PRIMARY KEY, row_count INTEGER NOT NULL CHECK (row_count >= 0)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS hookscreener_pause(
                 id INTEGER PRIMARY KEY CHECK (id = 1), until_ms INTEGER NOT NULL
             ) STRICT;",
        )
        .map_err(|_| SourceError::QuotaStore)?;
        Ok(Self(conn))
    }

    /// Serialize admission across processes and commit before any network I/O.
    pub fn reserve(
        &mut self,
        clock: impl FnOnce() -> Result<i64, SourceError>,
    ) -> Result<i64, SourceError> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| SourceError::QuotaStore)?;
        let now = clock()?;
        tx.execute(
            "DELETE FROM hookscreener_call WHERE at_ms <= ?1",
            [now - DAY_MS],
        )
        .map_err(|_| SourceError::QuotaStore)?;
        // Starting with the newest calls, find the first one that makes a new
        // reservation impossible. Its expiration releases enough of both budgets.
        let (newest, expires_after): (Option<i64>, Option<i64>) = tx
            .query_row(
                "SELECT MAX(at_ms), MAX(at_ms) FILTER (WHERE calls >= ?1 OR used_rows > ?2)
                 FROM (SELECT at_ms, COUNT(*) OVER recent AS calls,
                              SUM(row_count) OVER recent AS used_rows
                       FROM hookscreener_call
                       WINDOW recent AS (ORDER BY at_ms DESC ROWS UNBOUNDED PRECEDING))",
                params![DAILY_REQUESTS, DAILY_ROWS - RESERVED_ROWS],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|_| SourceError::QuotaStore)?;
        let mut until: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(until_ms), 0) FROM hookscreener_pause",
                [],
                |row| row.get(0),
            )
            .map_err(|_| SourceError::QuotaStore)?;
        if let Some(last) = newest {
            until = until.max(last.saturating_add(1_000));
        }
        if let Some(at) = expires_after {
            until = until.max(at.saturating_add(DAY_MS));
        }
        if until > now {
            return Err(SourceError::Wait {
                seconds: (until - now).unsigned_abs().div_ceil(1_000),
            });
        }
        tx.execute(
            "INSERT INTO hookscreener_call(at_ms,row_count) VALUES (?1,?2)",
            params![now, RESERVED_ROWS],
        )
        .map_err(|_| SourceError::QuotaStore)?;
        tx.commit().map_err(|_| SourceError::QuotaStore)?;
        Ok(now)
    }

    pub fn complete(&self, at: i64, rows: usize) -> Result<(), SourceError> {
        let rows = i64::try_from(rows).map_err(|_| SourceError::QuotaStore)?;
        self.0
            .execute(
                "UPDATE hookscreener_call SET row_count=?1 WHERE at_ms=?2",
                params![rows, at],
            )
            .map_err(|_| SourceError::QuotaStore)?;
        Ok(())
    }

    pub fn defer(&mut self, at: i64, until: i64) -> Result<(), SourceError> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| SourceError::QuotaStore)?;
        tx.execute(
            "UPDATE hookscreener_call SET row_count=0 WHERE at_ms=?1",
            [at],
        )
        .map_err(|_| SourceError::QuotaStore)?;
        tx.execute(
            "INSERT INTO hookscreener_pause VALUES (1,?1)
             ON CONFLICT(id) DO UPDATE SET until_ms=MAX(until_ms,excluded.until_ms)",
            [until],
        )
        .map_err(|_| SourceError::QuotaStore)?;
        tx.commit().map_err(|_| SourceError::QuotaStore)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn rolling_request_limit_survives_a_restart_and_recovers_at_the_boundary() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("quota.sqlite3");
        let mut quota = Quota::open(&path).unwrap();
        for i in 0..20 {
            let at = i * 1_000;
            quota.reserve(|| Ok(at)).unwrap();
            quota.complete(at, 1).unwrap();
        }
        drop(quota);
        let mut quota = Quota::open(&path).unwrap();
        assert_eq!(
            quota.reserve(|| Ok(DAY_MS - 1)),
            Err(SourceError::Wait { seconds: 1 })
        );
        quota.reserve(|| Ok(DAY_MS)).unwrap();
    }

    #[test]
    fn preserves_row_budget_for_unknown_outcomes_and_releases_only_known_usage() {
        let dir = tempdir().unwrap();
        let mut quota = Quota::open(&dir.path().join("quota.sqlite3")).unwrap();
        for i in 0..4 {
            quota.reserve(|| Ok(i * 1_000)).unwrap();
        }
        assert!(matches!(
            quota.reserve(|| Ok(4_000)),
            Err(SourceError::Wait { .. })
        ));
        quota.complete(1_000, 100).unwrap();
        quota.reserve(|| Ok(4_000)).unwrap();
    }

    #[test]
    fn wait_covers_all_expirations_needed_to_free_rows() {
        let dir = tempdir().unwrap();
        let mut quota = Quota::open(&dir.path().join("quota.sqlite3")).unwrap();
        for (i, rows) in [0, 100, 450, 450, 450, 450].into_iter().enumerate() {
            let at = i as i64 * 1_000;
            quota.reserve(|| Ok(at)).unwrap();
            quota.complete(at, rows).unwrap();
        }
        let next = DAY_MS + 2_000;
        assert_eq!(
            quota.reserve(|| Ok(6_000)),
            Err(SourceError::Wait { seconds: 86_396 })
        );
        assert_eq!(
            quota.reserve(|| Ok(next - 1)),
            Err(SourceError::Wait { seconds: 1 })
        );
        assert_eq!(quota.reserve(|| Ok(next)), Ok(next));
    }

    #[test]
    fn two_connections_cannot_reserve_the_same_second() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("quota.sqlite3");
        let barrier = std::sync::Barrier::new(2);
        let attempts = std::thread::scope(|scope| {
            let reserve = || {
                let mut quota = Quota::open(&path).unwrap();
                barrier.wait();
                quota.reserve(|| Ok(10_000))
            };
            let other = scope.spawn(reserve);
            [reserve(), other.join().unwrap()]
        });
        assert_eq!(attempts.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(attempts.contains(&Err(SourceError::Wait { seconds: 1 })));
    }
}
