//! Data for discovery. A source rate describes one venue and one settlement schedule.
mod candidates;
mod comparison;
mod parser;

pub use candidates::{ContractBinding, ContractKind, FundingCandidate, PerpetualSpec, Venue};
pub use comparison::FundingRateGroup;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaleReason {
    TooOld,
    FutureTimestamp,
    SnapshotStale,
    FundingPassed,
}

impl FundingSnapshot {
    /// For display, allow the documented feed delay plus one minute to update.
    fn timestamp_stale_reason(
        &self,
        timestamp: UtcInstant,
        now: UtcInstant,
    ) -> Option<StaleReason> {
        let age = now.signed_duration_since(timestamp);
        if age < chrono::TimeDelta::zero() {
            Some(StaleReason::FutureTimestamp)
        } else if age > chrono::TimeDelta::seconds(i64::from(self.delay_s) + 60) {
            Some(StaleReason::TooOld)
        } else {
            None
        }
    }

    pub fn stale_reason(&self, now: UtcInstant) -> Option<StaleReason> {
        self.timestamp_stale_reason(self.data_freshness, now)
    }

    pub fn rate_stale_reason(&self, rate: &FundingRate, now: UtcInstant) -> Option<StaleReason> {
        if rate.next_funding <= now {
            return Some(StaleReason::FundingPassed);
        }
        self.timestamp_stale_reason(rate.updated_at, now)
            .or_else(|| self.stale_reason(now).map(|_| StaleReason::SnapshotStale))
    }

    pub fn is_stale(&self, now: UtcInstant) -> bool {
        self.stale_reason(now).is_some()
    }

    pub fn rate_is_stale(&self, rate: &FundingRate, now: UtcInstant) -> bool {
        self.rate_stale_reason(rate, now).is_some()
    }
}
