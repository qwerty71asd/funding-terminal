use funding_core::{
    UtcInstant,
    market::{FundingSnapshot, StaleReason},
};
use serde::Serialize;
use std::time::SystemTime;
use tauri::{AppHandle, State, async_runtime};

/// Held only for this application session. A failed refresh keeps the last good response.
pub(super) type MarketCache = async_runtime::Mutex<Option<FundingSnapshot>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RateView {
    coin: String,
    venue: String,
    hourly_pct: String,
    interval_hours: u32,
    next_funding_ms: i64,
    updated_ms: i64,
    stale_reason: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SnapshotView {
    plan: String,
    delay_seconds: u32,
    freshness_ms: i64,
    checked_at_ms: i64,
    stale_reason: Option<&'static str>,
    rejected_rows: usize,
    rates: Vec<RateView>,
    candidate_count: usize,
}

fn reason_code(reason: StaleReason) -> &'static str {
    match reason {
        StaleReason::TooOld => "tooOld",
        StaleReason::FutureTimestamp => "futureTimestamp",
        StaleReason::SnapshotStale => "snapshotStale",
        StaleReason::FundingPassed => "fundingPassed",
    }
}

impl SnapshotView {
    fn from_snapshot(snapshot: &FundingSnapshot, now: UtcInstant) -> Self {
        let rates = snapshot
            .rates
            .iter()
            .map(|rate| RateView {
                coin: rate.coin.clone(),
                venue: rate.venue.clone(),
                hourly_pct: rate.rate_1h_pct.to_string(),
                interval_hours: rate.interval_h,
                next_funding_ms: rate.next_funding.timestamp_millis(),
                updated_ms: rate.updated_at.timestamp_millis(),
                stale_reason: snapshot.rate_stale_reason(rate, now).map(reason_code),
            })
            .collect();
        Self {
            plan: snapshot.plan.clone(),
            delay_seconds: snapshot.delay_s,
            freshness_ms: snapshot.data_freshness.timestamp_millis(),
            checked_at_ms: now.timestamp_millis(),
            stale_reason: snapshot.stale_reason(now).map(reason_code),
            rejected_rows: snapshot.rejected_rows,
            rates,
            // v0.2 has no account catalog or verified instrument bindings yet.
            candidate_count: snapshot.candidates(&[], &[], now).len(),
        }
    }
}

#[tauri::command]
pub(super) async fn hookscreener_key_configured() -> Result<bool, String> {
    async_runtime::spawn_blocking(funding_hookscreener::key_configured)
        .await
        .map_err(|_| "Не удалось проверить хранилище учётных данных.".to_owned())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(super) async fn save_hookscreener_key(key: String) -> Result<(), String> {
    async_runtime::spawn_blocking(move || funding_hookscreener::save_key(key))
        .await
        .map_err(|_| "Не удалось сохранить ключ в хранилище Windows.".to_owned())?
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(super) async fn refresh_funding(
    app: AppHandle,
    cache: State<'_, MarketCache>,
) -> Result<SnapshotView, String> {
    let quota_path = super::data_directory(&app)
        .map_err(|error| error.to_string())?
        .join("hookscreener-quota.sqlite3");
    let mut cache = cache.lock().await;
    let snapshot = funding_hookscreener::refresh(quota_path)
        .await
        .map_err(|error| error.to_string())?;
    let view = SnapshotView::from_snapshot(&snapshot, SystemTime::now().into());
    *cache = Some(snapshot);
    Ok(view)
}

/// Re-evaluate freshness using the local clock without consuming a provider request.
#[tauri::command]
pub(super) async fn funding_snapshot(
    cache: State<'_, MarketCache>,
) -> Result<Option<SnapshotView>, String> {
    Ok(cache
        .lock()
        .await
        .as_ref()
        .map(|snapshot| SnapshotView::from_snapshot(snapshot, SystemTime::now().into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use funding_core::market::parse_funding_snapshot;

    #[test]
    fn desktop_views_keep_decimal_rates_and_age_the_saved_snapshot() {
        let snapshot = parse_funding_snapshot(include_bytes!(
            "../../../../crates/funding-core/tests/fixtures/funding_rates.json"
        ))
        .unwrap();
        let now = UtcInstant::from_timestamp_millis(1_795_168_800_000).unwrap();
        let fresh = SnapshotView::from_snapshot(&snapshot, now);
        assert_eq!(fresh.plan, "PRO");
        assert_eq!(fresh.rates.len(), 2);
        assert_eq!(fresh.rates[0].hourly_pct, "-0.00125");
        assert_eq!(fresh.rates[1].hourly_pct, "0.00275");
        assert_eq!(fresh.rates[0].next_funding_ms, 1_795_190_400_000);
        assert_eq!(fresh.rates[1].next_funding_ms, 1_795_176_000_000);
        assert_eq!(fresh.candidate_count, 0);
        assert_eq!(fresh.checked_at_ms, now.timestamp_millis());
        assert_eq!(fresh.stale_reason, None);
        assert!(fresh.rates.iter().all(|row| row.stale_reason.is_none()));

        let later = UtcInstant::from_timestamp_millis(1_795_169_000_000).unwrap();
        let aged = SnapshotView::from_snapshot(&snapshot, later);
        assert_eq!(aged.stale_reason, Some("tooOld"));
        assert!(
            aged.rates
                .iter()
                .all(|row| row.stale_reason == Some("tooOld"))
        );
    }
}
