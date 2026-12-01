//! Read-only estimates for two USDT-settled linear perpetual positions.

use crate::{PeriodRatePct, UtcInstant};
use chrono::TimeDelta;
use rust_decimal::Decimal;

pub const FUNDING_MAX_AGE_SECONDS: i64 = 60;
pub const BOOK_MAX_AGE_SECONDS: i64 = 10;
pub const MAX_HORIZON_MINUTES: u32 = 7 * 24 * 60;
pub const MAX_IMPACT_PCT: Decimal = Decimal::from_parts(5, 0, 0, false, 1);
pub const MAX_RESIDUAL_USDT: Decimal = Decimal::ONE;

const MAX_LEVERAGE: Decimal = Decimal::from_parts(3, 0, 0, false, 0);
const VENUE_CLOCK_TOLERANCE_SECONDS: i64 = 2;

#[derive(Clone, Debug)]
pub struct ContractRules {
    /// Base asset represented by one venue quantity unit.
    pub base_per_contract: Decimal,
    pub quantity_step: Decimal,
    pub min_quantity: Decimal,
    pub max_quantity: Option<Decimal>,
    pub min_notional: Decimal,
    pub price_tick: Decimal,
    pub max_leverage: Decimal,
}

#[derive(Clone, Copy, Debug)]
pub struct BookLevel {
    pub price: Decimal,
    pub quantity: Decimal,
}

#[derive(Clone, Debug)]
pub struct QuoteBook {
    pub observed_at: UtcInstant,
    /// Descending by price. Quantities are in venue units.
    pub bids: Vec<BookLevel>,
    /// Ascending by price. Quantities are in venue units.
    pub asks: Vec<BookLevel>,
}

impl QuoteBook {
    pub fn is_fresh(&self, now: UtcInstant) -> bool {
        venue_timestamp_is_fresh(self.observed_at, now, BOOK_MAX_AGE_SECONDS)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FundingQuote {
    pub checked_at: UtcInstant,
    pub observed_at: UtcInstant,
    pub next_at: UtcInstant,
    pub interval_minutes: u32,
    pub period_rate: PeriodRatePct,
    pub mark_price: Decimal,
}

impl FundingQuote {
    pub fn is_fresh(&self, now: UtcInstant) -> bool {
        let check_age = now.signed_duration_since(self.checked_at);
        check_age >= TimeDelta::zero()
            && check_age <= TimeDelta::seconds(FUNDING_MAX_AGE_SECONDS)
            && venue_timestamp_is_fresh(self.observed_at, now, FUNDING_MAX_AGE_SECONDS)
            && self.next_at > now
    }
}

fn venue_timestamp_is_fresh(timestamp: UtcInstant, now: UtcInstant, max_age: i64) -> bool {
    let age = now.signed_duration_since(timestamp);
    age >= TimeDelta::seconds(-VENUE_CLOCK_TOLERANCE_SECONDS) && age <= TimeDelta::seconds(max_age)
}

#[derive(Clone, Debug)]
pub struct LegSnapshot {
    pub rules: ContractRules,
    pub book: QuoteBook,
    pub funding: FundingQuote,
    /// Fee as a ratio, e.g. 0.0005 is 0.05%.
    pub taker_fee_rate: Decimal,
    pub account_max_leverage: Option<Decimal>,
    /// Observed USDT available on the account, if the venue can identify it.
    pub available_margin: Option<Decimal>,
}

#[derive(Clone, Copy, Debug)]
pub struct PlanRequest {
    pub now: UtcInstant,
    /// Target USDT nominal per leg before rounding the common base quantity.
    pub target_notional: Decimal,
    pub requested_leverage: Decimal,
    pub horizon_minutes: u32,
    pub long_balance: Decimal,
    pub short_balance: Decimal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Long,
    Short,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputError {
    InvalidRequest,
    StaleFunding(Side),
    StaleBook(Side),
    InvalidMarketData(Side),
    Arithmetic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Issue {
    BelowMinimumQuantity,
    AboveMaximumQuantity,
    InsufficientEntryDepth,
    InsufficientExitDepth,
    BelowMinimumNotional,
    InsufficientMargin,
    ImpactAboveLimit,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub long: LegPlan,
    pub short: LegPlan,
    pub reference_price: Decimal,
    /// Signed Long minus Short base quantities and their value at the common reference price.
    pub residual_base: Decimal,
    pub residual_usdt: Decimal,
    pub residual_above_limit: bool,
    pub funding_events: Vec<FundingEvent>,
    pub funding_total: Decimal,
    pub fees_total: Option<Decimal>,
    pub funding_after_fees: Option<Decimal>,
}

#[derive(Clone, Debug)]
pub struct LegPlan {
    pub quantity: Decimal,
    pub base_quantity: Decimal,
    pub leverage: Decimal,
    pub available_margin: Decimal,
    pub entry: Option<FillEstimate>,
    pub exit: Option<FillEstimate>,
    pub initial_margin: Option<Decimal>,
    pub required_margin: Option<Decimal>,
    pub issues: Vec<Issue>,
}

#[derive(Clone, Copy, Debug)]
pub struct FillEstimate {
    pub average_price: Decimal,
    pub notional: Decimal,
    pub fee: Decimal,
    /// Absolute percentage away from the best price on the consumed side of the book.
    pub impact_pct: Decimal,
}

#[derive(Clone, Copy, Debug)]
pub struct FundingEvent {
    pub side: Side,
    pub at: UtcInstant,
    pub amount: Decimal,
}

pub fn calculate(
    long: &LegSnapshot,
    short: &LegSnapshot,
    request: PlanRequest,
) -> Result<Plan, InputError> {
    if request.target_notional <= Decimal::ZERO
        || request.requested_leverage < Decimal::ONE
        || !(1..=MAX_HORIZON_MINUTES).contains(&request.horizon_minutes)
        || request.long_balance < Decimal::ZERO
        || request.short_balance < Decimal::ZERO
    {
        return Err(InputError::InvalidRequest);
    }
    validate_leg(long, Side::Long, request.now)?;
    validate_leg(short, Side::Short, request.now)?;
    calculate_checked(long, short, request).ok_or(InputError::Arithmetic)
}

fn valid_book_side(levels: &[BookLevel], tick: Decimal, ascending: bool) -> bool {
    !levels.is_empty()
        && levels.iter().all(|level| {
            level.price > Decimal::ZERO
                && level.quantity > Decimal::ZERO
                && level.price.checked_rem(tick) == Some(Decimal::ZERO)
        })
        && levels.windows(2).all(|pair| {
            (pair[0].price < pair[1].price) == ascending && pair[0].price != pair[1].price
        })
}

fn validate_leg(leg: &LegSnapshot, side: Side, now: UtcInstant) -> Result<(), InputError> {
    if !leg.funding.is_fresh(now) {
        return Err(InputError::StaleFunding(side));
    }
    if !leg.book.is_fresh(now) {
        return Err(InputError::StaleBook(side));
    }
    let rules = &leg.rules;
    if leg.funding.interval_minutes == 0
        || leg.funding.mark_price <= Decimal::ZERO
        || rules.base_per_contract <= Decimal::ZERO
        || rules.quantity_step <= Decimal::ZERO
        || rules.min_quantity <= Decimal::ZERO
        || rules.min_notional < Decimal::ZERO
        || rules
            .max_quantity
            .is_some_and(|max| max < rules.min_quantity)
        || rules.price_tick <= Decimal::ZERO
        || rules.max_leverage < Decimal::ONE
        || leg
            .account_max_leverage
            .is_some_and(|max| max < Decimal::ONE)
        || leg
            .available_margin
            .is_some_and(|value| value < Decimal::ZERO)
        || !(Decimal::ZERO..=Decimal::ONE).contains(&leg.taker_fee_rate)
        || !valid_book_side(&leg.book.bids, rules.price_tick, false)
        || !valid_book_side(&leg.book.asks, rules.price_tick, true)
        || leg.book.bids[0].price >= leg.book.asks[0].price
    {
        return Err(InputError::InvalidMarketData(side));
    }
    Ok(())
}

fn calculate_checked(
    long: &LegSnapshot,
    short: &LegSnapshot,
    request: PlanRequest,
) -> Option<Plan> {
    let reference_price = long.book.asks[0].price.max(short.book.bids[0].price);
    let long_plan = plan_leg(long, Side::Long, request, reference_price)?;
    let short_plan = plan_leg(short, Side::Short, request, reference_price)?;
    let residual_base = long_plan
        .base_quantity
        .checked_sub(short_plan.base_quantity)?;
    let residual_usdt = residual_base.checked_mul(reference_price)?;
    let horizon_end = request
        .now
        .checked_add_signed(TimeDelta::minutes(i64::from(request.horizon_minutes)))?;
    let mut funding_events = Vec::new();
    append_funding_events(
        &mut funding_events,
        long.funding,
        &long_plan,
        Side::Long,
        horizon_end,
    )?;
    append_funding_events(
        &mut funding_events,
        short.funding,
        &short_plan,
        Side::Short,
        horizon_end,
    )?;
    funding_events.sort_by_key(|event| event.at);
    let funding_total = funding_events
        .iter()
        .try_fold(Decimal::ZERO, |total, event| {
            total.checked_add(event.amount)
        })?;
    let mut fees_total = None;
    let mut funding_after_fees = None;
    if let (Some(long_entry), Some(long_exit), Some(short_entry), Some(short_exit)) = (
        long_plan.entry,
        long_plan.exit,
        short_plan.entry,
        short_plan.exit,
    ) {
        let fees = long_entry
            .fee
            .checked_add(long_exit.fee)?
            .checked_add(short_entry.fee)?
            .checked_add(short_exit.fee)?;
        fees_total = Some(fees);
        funding_after_fees = Some(funding_total.checked_sub(fees)?);
    }
    Some(Plan {
        long: long_plan,
        short: short_plan,
        reference_price,
        residual_base,
        residual_usdt,
        residual_above_limit: residual_usdt.abs() > MAX_RESIDUAL_USDT,
        funding_events,
        funding_total,
        fees_total,
        funding_after_fees,
    })
}

fn plan_leg(
    snapshot: &LegSnapshot,
    side: Side,
    request: PlanRequest,
    reference_price: Decimal,
) -> Option<LegPlan> {
    let rules = &snapshot.rules;
    let step_notional = rules
        .quantity_step
        .checked_mul(rules.base_per_contract)?
        .checked_mul(reference_price)?;
    let remainder = request.target_notional.checked_rem(step_notional)?;
    let steps = request
        .target_notional
        .checked_sub(remainder)?
        .checked_div(step_notional)?;
    let quantity = steps.checked_mul(rules.quantity_step)?;
    let base_quantity = quantity.checked_mul(rules.base_per_contract)?;
    let leverage = request
        .requested_leverage
        .min(MAX_LEVERAGE)
        .min(rules.max_leverage)
        .min(snapshot.account_max_leverage.unwrap_or(MAX_LEVERAGE));
    let paper_balance = match side {
        Side::Long => request.long_balance,
        Side::Short => request.short_balance,
    };
    let available_margin = paper_balance.min(snapshot.available_margin.unwrap_or(paper_balance));
    let mut issues = Vec::new();
    if quantity < rules.min_quantity {
        issues.push(Issue::BelowMinimumQuantity);
    }
    if rules.max_quantity.is_some_and(|max| quantity > max) {
        issues.push(Issue::AboveMaximumQuantity);
    }
    let mut plan = LegPlan {
        quantity,
        base_quantity,
        leverage,
        available_margin,
        issues,
        entry: None,
        exit: None,
        initial_margin: None,
        required_margin: None,
    };
    if quantity.is_zero() {
        return Some(plan);
    }

    let (entry_levels, exit_levels) = match side {
        Side::Long => (&snapshot.book.asks, &snapshot.book.bids),
        Side::Short => (&snapshot.book.bids, &snapshot.book.asks),
    };
    plan.entry = estimate_fill(entry_levels, quantity, base_quantity, snapshot)?;
    plan.exit = estimate_fill(exit_levels, quantity, base_quantity, snapshot)?;
    if let Some(entry) = plan.entry {
        if entry.notional < rules.min_notional {
            plan.issues.push(Issue::BelowMinimumNotional);
        }
        let margin = entry.notional.checked_div(leverage)?;
        plan.initial_margin = Some(margin);
        let entry_margin = margin.checked_add(entry.fee)?;
        if let Some(exit) = plan.exit {
            plan.required_margin = Some(entry_margin.checked_add(exit.fee)?);
        }
        if plan.required_margin.unwrap_or(entry_margin) > available_margin {
            plan.issues.push(Issue::InsufficientMargin);
        }
    } else {
        plan.issues.push(Issue::InsufficientEntryDepth);
    }
    if plan.exit.is_none() {
        plan.issues.push(Issue::InsufficientExitDepth);
    }
    if [plan.entry, plan.exit]
        .into_iter()
        .flatten()
        .any(|fill| fill.impact_pct > MAX_IMPACT_PCT)
    {
        plan.issues.push(Issue::ImpactAboveLimit);
    }
    Some(plan)
}

// Outer Option identifies arithmetic failure. Inner Option indicates incomplete depth.
fn estimate_fill(
    levels: &[BookLevel],
    quantity: Decimal,
    base_quantity: Decimal,
    snapshot: &LegSnapshot,
) -> Option<Option<FillEstimate>> {
    let mut remaining = quantity;
    let mut notional = Decimal::ZERO;
    for level in levels {
        let consumed = remaining.min(level.quantity);
        let base = consumed.checked_mul(snapshot.rules.base_per_contract)?;
        notional = notional.checked_add(level.price.checked_mul(base)?)?;
        remaining = remaining.checked_sub(consumed)?;
        if remaining.is_zero() {
            break;
        }
    }
    if !remaining.is_zero() {
        return Some(None);
    }
    let average_price = notional.checked_div(base_quantity)?;
    let price_difference = average_price.checked_sub(levels[0].price)?.abs();
    Some(Some(FillEstimate {
        average_price,
        notional,
        fee: notional.checked_mul(snapshot.taker_fee_rate)?,
        impact_pct: price_difference
            .checked_div(levels[0].price)?
            .checked_mul(Decimal::ONE_HUNDRED)?,
    }))
}

fn append_funding_events(
    events: &mut Vec<FundingEvent>,
    quote: FundingQuote,
    leg: &LegPlan,
    side: Side,
    end: UtcInstant,
) -> Option<()> {
    if leg.quantity.is_zero() || quote.next_at > end {
        return Some(());
    }
    let notional = leg.base_quantity.checked_mul(quote.mark_price)?;
    let rate = quote
        .period_rate
        .value()
        .checked_div(Decimal::ONE_HUNDRED)?;
    let amount = notional.checked_mul(rate)?;
    let amount = match side {
        Side::Long => -amount,
        Side::Short => amount,
    };
    let interval = TimeDelta::minutes(i64::from(quote.interval_minutes));
    let mut at = quote.next_at;
    loop {
        events.push(FundingEvent { side, at, amount });
        if end.signed_duration_since(at) < interval {
            break;
        }
        at = at.checked_add_signed(interval)?;
    }
    Some(())
}
