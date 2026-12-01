use super::{FundingRate, FundingSnapshot};
use crate::{HourlyRatePct, PeriodRatePct};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

const COMPARISON_HOURS: u32 = 8;

#[derive(Debug, PartialEq, Eq)]
pub struct FundingRateGroup<'a> {
    pub coin: &'a str,
    pub rates: Vec<&'a FundingRate>,
    /// Difference in percentage points over the eight-hour comparison horizon.
    pub spread_eight_hours_pct: Option<Decimal>,
}

impl FundingRate {
    pub fn interval_pct(&self) -> Option<PeriodRatePct> {
        scaled_rate(self.rate_1h_pct, self.interval_h).map(Into::into)
    }

    pub fn eight_hour_pct(&self) -> Option<Decimal> {
        scaled_rate(self.rate_1h_pct, COMPARISON_HOURS)
    }
}

impl FundingSnapshot {
    /// Compare all valid source rows, independent of credentials and instrument bindings.
    pub fn rate_groups(&self) -> Vec<FundingRateGroup<'_>> {
        let mut by_coin: BTreeMap<&str, Vec<&FundingRate>> = BTreeMap::new();
        for rate in &self.rates {
            by_coin.entry(&rate.coin).or_default().push(rate);
        }
        by_coin
            .into_iter()
            .map(|(coin, mut rates)| {
                rates.sort_by(|a, b| {
                    a.rate_1h_pct
                        .cmp(&b.rate_1h_pct)
                        .then_with(|| a.venue.cmp(&b.venue))
                });
                let spread_eight_hours_pct = match rates.as_slice() {
                    [low, .., high] => {
                        scaled_spread(low.rate_1h_pct, high.rate_1h_pct, COMPARISON_HOURS)
                    }
                    _ => None,
                };
                FundingRateGroup {
                    coin,
                    rates,
                    spread_eight_hours_pct,
                }
            })
            .collect()
    }
}

fn scaled_rate(rate: HourlyRatePct, multiplier: u32) -> Option<Decimal> {
    let rate = rate.value();
    exact_decimal(rate.mantissa(), rate.scale(), multiplier)
}

pub(super) fn scaled_spread(
    low: HourlyRatePct,
    high: HourlyRatePct,
    multiplier: u32,
) -> Option<Decimal> {
    let low = low.value().normalize();
    let high = high.value().normalize();
    let scale = low.scale().max(high.scale());
    let align = |value: Decimal| {
        value
            .mantissa()
            .checked_mul(10_i128.pow(scale - value.scale()))
    };
    exact_decimal(align(high)?.checked_sub(align(low)?)?, scale, multiplier)
}

/// Keep all digits until the final conversion to the 96-bit Decimal coefficient.
fn exact_decimal(coefficient: i128, mut scale: u32, multiplier: u32) -> Option<Decimal> {
    let mut magnitude = coefficient
        .unsigned_abs()
        .checked_mul(u128::from(multiplier))?;
    while scale > 0 && magnitude % 10 == 0 {
        magnitude /= 10;
        scale -= 1;
    }
    let coefficient = i128::try_from(magnitude).ok()? * coefficient.signum();
    Decimal::try_from_i128_with_scale(coefficient, scale).ok()
}
