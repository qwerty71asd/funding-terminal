//! Data for discovery. A source rate describes one venue and one settlement schedule.
mod candidates;
mod parser;

pub use candidates::{ContractBinding, ContractKind, FundingCandidate, PerpetualSpec, Venue};
pub use parser::{parse_funding_snapshot, SnapshotError};

use crate::{HourlyRatePct, UtcInstant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundingRate {
    pub coin: String,
    pub venue: String,
    pub rate_1h_pct: HourlyRatePct,
    pub interval_h: u32,
    pub next_funding: UtcInstant,
    pub updated_at: UtcInstant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundingSnapshot {
    pub plan: String,
    pub delay_s: u32,
    pub data_freshness: UtcInstant,
    pub rates: Vec<FundingRate>,
    /// Malformed, superseded, duplicate, or ambiguous rows omitted from the result.
    pub rejected_rows: usize,
}

impl FundingSnapshot {
    /// For display, allow the documented feed delay plus one minute to update.
    fn timestamp_is_stale(&self, timestamp: UtcInstant, now: UtcInstant) -> bool {
        let age = now.signed_duration_since(timestamp);
        age < chrono::TimeDelta::zero()
            || age > chrono::TimeDelta::seconds(i64::from(self.delay_s) + 60)
    }

    pub fn is_stale(&self, now: UtcInstant) -> bool {
        self.timestamp_is_stale(self.data_freshness, now)
    }

    pub fn rate_is_stale(&self, rate: &FundingRate, now: UtcInstant) -> bool {
        self.is_stale(now)
            || self.timestamp_is_stale(rate.updated_at, now)
            || rate.next_funding <= now
    }
}
