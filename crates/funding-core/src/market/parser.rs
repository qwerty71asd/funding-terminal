use super::{FundingRate, FundingSnapshot};
use crate::{HourlyRatePct, UtcInstant};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{collections::BTreeMap, error::Error, fmt};

/// Avoid propagating raw provider data into logs or the desktop UI.
#[derive(Debug, PartialEq, Eq)]
pub struct SnapshotError;

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Некорректный снимок ставок HookScreener.")
    }
}

impl Error for SnapshotError {}

#[derive(Deserialize)]
struct Envelope<'a> {
    plan: String,
    delay_s: u32,
    data_freshness_ts: i64,
    #[serde(borrow)]
    rates: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct RateRow<'a> {
    coin: String,
    venue: String,
    #[serde(borrow)]
    rate_1h_pct: &'a RawValue,
    interval_h: u32,
    next_funding_ts: i64,
    updated_ts: i64,
}

fn timestamp(milliseconds: i64) -> Option<UtcInstant> {
    // The published contract shows contemporary, 13-digit epoch milliseconds.
    // Receiving seconds or microseconds indicates a different wire contract.
    (1_000_000_000_000..10_000_000_000_000)
        .contains(&milliseconds)
        .then(|| UtcInstant::from_timestamp_millis(milliseconds))
        .flatten()
}

/// Parse a JSON number without an intermediate f64, including scientific notation.
fn hourly_rate(raw: &RawValue) -> Option<HourlyRatePct> {
    let token = raw.get();
    let (base, exponent) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let exponent: i32 = exponent.parse().ok()?;
    let unsigned = base.strip_prefix('-').unwrap_or(base);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = format!("{whole}{fraction}");
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some(Decimal::ZERO.into());
    }
    let mantissa = significant.trim_end_matches('0');
    let trailing_zeros = i32::try_from(significant.len() - mantissa.len()).ok()?;
    let scale = i32::try_from(fraction.len())
        .ok()?
        .checked_sub(exponent)?
        .checked_sub(trailing_zeros)?;
    if mantissa.len() > 29 || !(-28..=28).contains(&scale) {
        return None;
    }
    let mut coefficient: i128 = mantissa.parse().ok()?;
    if scale < 0 {
        coefficient = coefficient.checked_mul(10_i128.pow(scale.unsigned_abs()))?;
    }
    if base.starts_with('-') {
        coefficient = -coefficient;
    }
    Decimal::try_from_i128_with_scale(coefficient, scale.max(0) as u32)
        .ok()
        .map(Into::into)
}

fn identifier(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

fn parse_row(raw: &RawValue) -> Option<FundingRate> {
    let row: RateRow<'_> = serde_json::from_str(raw.get()).ok()?;
    if row.interval_h == 0
        || !identifier(&row.coin)
        || !identifier(&row.venue)
        || row.next_funding_ts <= row.updated_ts
    {
        return None;
    }
    Some(FundingRate {
        coin: row.coin,
        venue: row.venue,
        rate_1h_pct: hourly_rate(row.rate_1h_pct)?,
        interval_h: row.interval_h,
        next_funding: timestamp(row.next_funding_ts)?,
        updated_at: timestamp(row.updated_ts)?,
    })
}

/// Retain the latest unambiguous observation for each exact (coin, venue) key.
/// Conflicting rows at the same latest timestamp invalidate that key.
pub fn parse_funding_snapshot(body: &[u8]) -> Result<FundingSnapshot, SnapshotError> {
    let envelope: Envelope<'_> = serde_json::from_slice(body).map_err(|_| SnapshotError)?;
    if !identifier(&envelope.plan) {
        return Err(SnapshotError);
    }
    let data_freshness = timestamp(envelope.data_freshness_ts).ok_or(SnapshotError)?;
    let total = envelope.rates.len();
    let mut latest = BTreeMap::new();
    for rate in envelope.rates.into_iter().filter_map(parse_row) {
        let observation = latest
            .entry((rate.coin.clone(), rate.venue.clone()))
            .or_insert_with(|| (rate.updated_at, Some(rate.clone())));
        if rate.updated_at > observation.0 {
            *observation = (rate.updated_at, Some(rate));
        } else if rate.updated_at == observation.0 && observation.1.as_ref() != Some(&rate) {
            observation.1 = None;
        }
    }
    let rates: Vec<_> = latest.into_values().filter_map(|(_, rate)| rate).collect();
    if total != 0 && rates.is_empty() {
        return Err(SnapshotError);
    }
    Ok(FundingSnapshot {
        plan: envelope.plan,
        delay_s: envelope.delay_s,
        data_freshness,
        rejected_rows: total - rates.len(),
        rates,
    })
}
