use super::{FundingRate, FundingSnapshot};
use crate::{HourlyRatePct, UtcInstant};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Venue {
    Bybit,
    Okx,
}

impl Venue {
    pub fn source_id(self) -> &'static str {
        match self {
            Self::Bybit => "bybit_futures",
            Self::Okx => "okx_futures",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContractKind {
    Linear,
    Inverse,
}

/// Economic identity verified separately from the provider's coin label.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PerpetualSpec<'a> {
    pub underlying_id: &'a str,
    pub quote: &'a str,
    pub settlement: &'a str,
    pub kind: ContractKind,
    /// Underlying units per price unit (e.g. 1000 for a price per 1000 tokens).
    /// Venue-specific order lot sizes are a separate preflight concern.
    pub price_unit_multiplier: Decimal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractBinding<'a> {
    pub venue: Venue,
    pub source_coin: &'a str,
    pub exchange_instrument: &'a str,
    pub spec: PerpetualSpec<'a>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct FundingCandidate<'a> {
    pub long: &'a FundingRate,
    pub short: &'a FundingRate,
    pub spread_1h_pct: HourlyRatePct,
    pub stale: bool,
}

/// Do not turn an unrepresentable spread into a rounded opportunity.
fn exact_spread(low: HourlyRatePct, high: HourlyRatePct) -> Option<HourlyRatePct> {
    let low = low.value().normalize();
    let high = high.value().normalize();
    let mut scale = low.scale().max(high.scale());
    let align = |value: Decimal| {
        value
            .mantissa()
            .checked_mul(10_i128.pow(scale - value.scale()))
    };
    let mut difference = align(high)?.checked_sub(align(low)?)?;
    while scale > 0 && difference % 10 == 0 {
        difference /= 10;
        scale -= 1;
    }
    Decimal::try_from_i128_with_scale(difference, scale)
        .ok()
        .map(Into::into)
}

impl FundingSnapshot {
    /// Pair only contracts identified by a trusted catalog on explicitly selected venues.
    /// A snapshot alone cannot establish settlement currency, contract basis or multiplier.
    pub fn candidates(
        &self,
        allowed: &[Venue],
        bindings: &[ContractBinding<'_>],
        now: UtcInstant,
    ) -> Vec<FundingCandidate<'_>> {
        let mut groups: BTreeMap<_, BTreeMap<Venue, Option<&FundingRate>>> = BTreeMap::new();
        for rate in &self.rates {
            let mut matches = bindings.iter().filter(|binding| {
                binding.source_coin == rate.coin && binding.venue.source_id() == rate.venue
            });
            let Some(binding) = matches.next() else {
                continue;
            };
            if !allowed.contains(&binding.venue)
                || binding.exchange_instrument.trim().is_empty()
                || binding.spec.underlying_id.trim().is_empty()
                || binding.spec.quote.trim().is_empty()
                || binding.spec.settlement.trim().is_empty()
                || binding.spec.price_unit_multiplier <= Decimal::ZERO
                || matches.any(|other| other != binding)
            {
                continue;
            }
            // Multiple provider rows for the same economic leg are ambiguous.
            groups
                .entry(&binding.spec)
                .or_default()
                .entry(binding.venue)
                .and_modify(|leg| *leg = None)
                .or_insert(Some(rate));
        }
        groups
            .into_values()
            .filter_map(|legs| {
                let a = (*legs.get(&Venue::Bybit)?)?;
                let b = (*legs.get(&Venue::Okx)?)?;
                let (long, short) = match a.rate_1h_pct.cmp(&b.rate_1h_pct) {
                    std::cmp::Ordering::Less => (a, b),
                    std::cmp::Ordering::Greater => (b, a),
                    std::cmp::Ordering::Equal => return None,
                };
                Some(FundingCandidate {
                    long,
                    short,
                    spread_1h_pct: exact_spread(long.rate_1h_pct, short.rate_1h_pct)?,
                    stale: self.rate_is_stale(long, now) || self.rate_is_stale(short, now),
                })
            })
            .collect()
    }
}
