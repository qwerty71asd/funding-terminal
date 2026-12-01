use funding_core::{
    UtcInstant,
    market::{ContractBinding, FundingSnapshot, StaleReason, Venue},
};
use funding_exchanges::{VerifiedInstrument, public_instruments};
use serde::Serialize;
use std::time::SystemTime;
use tauri::{AppHandle, State, async_runtime};

use super::{
    DesktopProfile,
    accounts::{self, AccountOperations},
};

/// Held only for this application session. A failed refresh keeps the last good response.
pub(super) type MarketCache = async_runtime::Mutex<MarketSession>;

#[derive(Default)]
pub(super) struct MarketSession {
    snapshot: Option<FundingSnapshot>,
    instruments: Option<Vec<VerifiedInstrument>>,
    catalog_incomplete: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RateView {
    coin: String,
    venue: String,
    hourly_pct: String,
    interval_pct: Option<String>,
    eight_hour_pct: Option<String>,
    interval_hours: u32,
    next_funding_ms: i64,
    updated_ms: i64,
    stale_reason: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RateGroupView {
    coin: String,
    rates: Vec<RateView>,
    spread_eight_hours_pct: Option<String>,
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
    rate_groups: Vec<RateGroupView>,
    catalog_ready: bool,
    catalog_incomplete: bool,
    candidates: Vec<CandidateView>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CandidateView {
    coin: String,
    long_venue: String,
    short_venue: String,
    long_instrument: String,
    short_instrument: String,
    long_hourly_pct: String,
    short_hourly_pct: String,
    long_funding_ms: i64,
    short_funding_ms: i64,
    spread_hourly_pct: String,
    stale: bool,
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
    fn from_snapshot(
        snapshot: &FundingSnapshot,
        now: UtcInstant,
        venues: &[Venue],
        catalog: Option<&[ContractBinding<'_>]>,
    ) -> Self {
        let rate_groups = snapshot
            .rate_groups()
            .into_iter()
            .map(|group| RateGroupView {
                coin: group.coin.to_owned(),
                rates: group
                    .rates
                    .into_iter()
                    .map(|rate| RateView {
                        coin: rate.coin.clone(),
                        venue: rate.venue.clone(),
                        hourly_pct: rate.rate_1h_pct.to_string(),
                        interval_pct: rate.interval_pct().map(|pct| pct.to_string()),
                        eight_hour_pct: rate.eight_hour_pct().map(|pct| pct.to_string()),
                        interval_hours: rate.interval_h,
                        next_funding_ms: rate.next_funding.timestamp_millis(),
                        updated_ms: rate.updated_at.timestamp_millis(),
                        stale_reason: snapshot.rate_stale_reason(rate, now).map(reason_code),
                    })
                    .collect(),
                spread_eight_hours_pct: group.spread_eight_hours_pct.map(|pct| pct.to_string()),
            })
            .collect();
        let bindings = catalog.unwrap_or_default();
        let instrument = |coin: &str, venue: &str| {
            bindings
                .iter()
                .find(|binding| binding.source_coin == coin && binding.venue.source_id() == venue)
                .map(|binding| binding.exchange_instrument.to_owned())
        };
        let candidates: Vec<_> = snapshot
            .candidates(venues, bindings, now)
            .into_iter()
            .filter_map(|candidate| {
                Some(CandidateView {
                    coin: candidate.long.coin.clone(),
                    long_venue: candidate.long.venue.clone(),
                    short_venue: candidate.short.venue.clone(),
                    long_instrument: instrument(&candidate.long.coin, &candidate.long.venue)?,
                    short_instrument: instrument(&candidate.short.coin, &candidate.short.venue)?,
                    long_hourly_pct: candidate.long.rate_1h_pct.to_string(),
                    short_hourly_pct: candidate.short.rate_1h_pct.to_string(),
                    long_funding_ms: candidate.long.next_funding.timestamp_millis(),
                    short_funding_ms: candidate.short.next_funding.timestamp_millis(),
                    spread_hourly_pct: candidate.spread_1h_pct.to_string(),
                    stale: candidate.stale,
                })
            })
            .collect();
        Self {
            plan: snapshot.plan.clone(),
            delay_seconds: snapshot.delay_s,
            freshness_ms: snapshot.data_freshness.timestamp_millis(),
            checked_at_ms: now.timestamp_millis(),
            stale_reason: snapshot.stale_reason(now).map(reason_code),
            rejected_rows: snapshot.rejected_rows,
            rate_groups,
            catalog_ready: catalog.is_some(),
            catalog_incomplete: false,
            candidates,
        }
    }
}

impl MarketSession {
    pub(super) fn contains_pair(
        &self,
        long_venue: Venue,
        long_instrument: &str,
        short_venue: Venue,
        short_instrument: &str,
    ) -> bool {
        self.view(&[long_venue, short_venue]).is_some_and(|view| {
            view.candidates.iter().any(|candidate| {
                candidate.long_venue == long_venue.source_id()
                    && candidate.long_instrument == long_instrument
                    && candidate.short_venue == short_venue.source_id()
                    && candidate.short_instrument == short_instrument
            })
        })
    }

    fn view(&self, venues: &[Venue]) -> Option<SnapshotView> {
        let snapshot = self.snapshot.as_ref()?;
        let bindings = self.instruments.as_ref().map(|instruments| {
            instruments
                .iter()
                .map(VerifiedInstrument::binding)
                .collect::<Vec<_>>()
        });
        let mut view = SnapshotView::from_snapshot(
            snapshot,
            SystemTime::now().into(),
            venues,
            bindings.as_deref(),
        );
        view.catalog_incomplete = self.catalog_incomplete;
        Some(view)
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
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
) -> Result<SnapshotView, String> {
    let quota_path = super::data_directory(&app)
        .map_err(|error| error.to_string())?
        .join("hookscreener-quota.sqlite3");
    let mut cache = cache.lock().await;
    let snapshot = funding_hookscreener::refresh(quota_path)
        .await
        .map_err(|error| error.to_string())?;
    cache.snapshot = Some(snapshot);
    let venues = accounts::enabled_venues(&app, &state, &operations).await;
    cache
        .view(&venues)
        .ok_or_else(|| "Снимок недоступен.".to_owned())
}

/// Re-evaluate freshness using the local clock without consuming a provider request.
#[tauri::command]
pub(super) async fn funding_snapshot(
    app: AppHandle,
    cache: State<'_, MarketCache>,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
) -> Result<Option<SnapshotView>, String> {
    let cache = cache.lock().await;
    let venues = accounts::enabled_venues(&app, &state, &operations).await;
    Ok(cache.view(&venues))
}

#[tauri::command]
pub(super) async fn refresh_exchange_catalog(
    app: AppHandle,
    cache: State<'_, MarketCache>,
    state: State<'_, DesktopProfile>,
    operations: State<'_, AccountOperations>,
) -> Result<Option<SnapshotView>, String> {
    let mut cache = cache.lock().await;
    let venues = accounts::enabled_venues(&app, &state, &operations).await;
    if !venues.contains(&Venue::Bybit) || !venues.contains(&Venue::Okx) {
        return Err("Добавьте ключи Bybit и OKX для персональной выдачи.".to_owned());
    }
    let mut bybit = public_instruments(Venue::Bybit)
        .await
        .map_err(|error| format!("Bybit · {error}"))?;
    let okx = public_instruments(Venue::Okx)
        .await
        .map_err(|error| format!("OKX · {error}"))?;
    cache.catalog_incomplete = bybit.incomplete || okx.incomplete;
    bybit.instruments.extend(okx.instruments);
    cache.instruments = Some(bybit.instruments);
    let venues = accounts::enabled_venues(&app, &state, &operations).await;
    Ok(cache.view(&venues))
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
        let fresh = SnapshotView::from_snapshot(&snapshot, now, &[], None);
        assert_eq!(fresh.plan, "PRO");
        assert_eq!(fresh.rate_groups.len(), 1);
        let btc = &fresh.rate_groups[0];
        assert_eq!(btc.coin, "BTC");
        assert_eq!(btc.spread_eight_hours_pct.as_deref(), Some("0.032"));
        assert_eq!(btc.rates.len(), 2);
        assert_eq!(btc.rates[0].hourly_pct, "-0.00125");
        assert_eq!(btc.rates[1].hourly_pct, "0.00275");
        assert_eq!(btc.rates[1].interval_pct.as_deref(), Some("0.011"));
        assert_eq!(btc.rates[1].eight_hour_pct.as_deref(), Some("0.022"));
        assert_eq!(btc.rates[0].next_funding_ms, 1_795_190_400_000);
        assert_eq!(btc.rates[1].next_funding_ms, 1_795_176_000_000);
        assert!(fresh.candidates.is_empty());
        assert_eq!(fresh.checked_at_ms, now.timestamp_millis());
        assert_eq!(fresh.stale_reason, None);
        assert!(btc.rates.iter().all(|row| row.stale_reason.is_none()));
        let wire = serde_json::to_value(fresh).unwrap();
        assert!(wire.get("rates").is_none());
        assert_eq!(wire["rateGroups"][0]["spreadEightHoursPct"], "0.032");
        assert_eq!(wire["rateGroups"][0]["rates"][1]["eightHourPct"], "0.022");

        let later = UtcInstant::from_timestamp_millis(1_795_169_000_000).unwrap();
        let aged = SnapshotView::from_snapshot(&snapshot, later, &[], None);
        assert_eq!(aged.stale_reason, Some("tooOld"));
        assert!(
            aged.rate_groups[0]
                .rates
                .iter()
                .all(|row| row.stale_reason == Some("tooOld"))
        );
    }

    #[test]
    fn only_linked_venues_with_verified_bindings_produce_visible_pairs() {
        use funding_core::market::{ContractKind, PerpetualSpec};

        let snapshot = parse_funding_snapshot(include_bytes!(
            "../../../../crates/funding-core/tests/fixtures/funding_rates.json"
        ))
        .unwrap();
        let now = UtcInstant::from_timestamp_millis(1_795_168_800_000).unwrap();
        let spec = PerpetualSpec {
            underlying_id: "BTC",
            quote: "USDT",
            settlement: "USDT",
            kind: ContractKind::Linear,
            price_unit_multiplier: "1".parse().unwrap(),
        };
        let bindings = [
            ContractBinding {
                venue: Venue::Bybit,
                source_coin: "BTC",
                exchange_instrument: "BTCUSDT",
                spec: spec.clone(),
            },
            ContractBinding {
                venue: Venue::Okx,
                source_coin: "BTC",
                exchange_instrument: "BTC-USDT-SWAP",
                spec,
            },
        ];
        let pair = [Venue::Bybit, Venue::Okx];
        assert!(
            SnapshotView::from_snapshot(&snapshot, now, &pair, None)
                .candidates
                .is_empty()
        );
        let disconnected = SnapshotView::from_snapshot(&snapshot, now, &pair[..1], Some(&bindings));
        assert!(disconnected.catalog_ready);
        assert!(disconnected.candidates.is_empty());
        let view = SnapshotView::from_snapshot(&snapshot, now, &pair, Some(&bindings));
        assert_eq!(view.candidates.len(), 1);
        let candidate = &view.candidates[0];
        assert_eq!(candidate.long_instrument, "BTCUSDT");
        assert_eq!(candidate.short_instrument, "BTC-USDT-SWAP");
        assert_eq!(candidate.spread_hourly_pct, "0.004");
        assert_ne!(candidate.long_funding_ms, candidate.short_funding_ms);
        assert!(!candidate.stale);
    }
}
