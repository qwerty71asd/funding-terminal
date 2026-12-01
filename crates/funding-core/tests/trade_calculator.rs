use chrono::{TimeDelta, Utc};
use funding_core::calculator::{
    calculate, BookLevel, ContractRules, FundingQuote, InputError, Issue, LegSnapshot, PlanRequest,
    QuoteBook, Side,
};
use funding_core::UtcInstant;
use rust_decimal::Decimal;

fn decimal(value: &str) -> Decimal {
    Decimal::from_str_exact(value).unwrap()
}

fn level(price: &str, quantity: &str) -> BookLevel {
    BookLevel {
        price: decimal(price),
        quantity: decimal(quantity),
    }
}

fn now() -> UtcInstant {
    "2026-11-26T10:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap()
}

fn scenario() -> (LegSnapshot, LegSnapshot, PlanRequest) {
    let now = now();
    let long = LegSnapshot {
        rules: ContractRules {
            base_per_contract: Decimal::ONE,
            quantity_step: decimal("0.1"),
            min_quantity: decimal("0.1"),
            max_quantity: Some(decimal("10")),
            min_notional: decimal("10"),
            price_tick: decimal("0.1"),
            max_leverage: decimal("5"),
        },
        book: QuoteBook {
            observed_at: now,
            bids: vec![level("99", "2")],
            asks: vec![level("100", "0.5"), level("101", "0.5")],
        },
        funding: FundingQuote {
            checked_at: now,
            observed_at: now,
            next_at: now + TimeDelta::hours(2),
            interval_minutes: 240,
            period_rate: "0.01".parse().unwrap(),
            mark_price: decimal("101"),
        },
        taker_fee_rate: decimal("0.0005"),
        account_max_leverage: Some(decimal("2")),
        available_margin: None,
    };
    let short = LegSnapshot {
        rules: ContractRules {
            base_per_contract: decimal("0.03"),
            quantity_step: Decimal::ONE,
            min_quantity: Decimal::ONE,
            max_quantity: Some(decimal("100")),
            min_notional: decimal("10"),
            price_tick: Decimal::ONE,
            max_leverage: decimal("2.5"),
        },
        book: QuoteBook {
            observed_at: now,
            bids: vec![level("98", "35")],
            asks: vec![level("100", "35")],
        },
        funding: FundingQuote {
            checked_at: now,
            observed_at: now,
            next_at: now + TimeDelta::hours(1),
            interval_minutes: 120,
            period_rate: "0.02".parse().unwrap(),
            mark_price: decimal("98"),
        },
        taker_fee_rate: decimal("0.001"),
        account_max_leverage: None,
        available_margin: Some(decimal("42")),
    };
    let request = PlanRequest {
        now,
        target_notional: decimal("100"),
        requested_leverage: decimal("8"),
        horizon_minutes: 180,
        long_balance: decimal("55"),
        short_balance: decimal("45"),
    };
    (long, short, request)
}

#[test]
fn sizes_independent_legs_and_itemizes_the_funding_horizon() {
    let (long, short, request) = scenario();
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(plan.long.quantity, Decimal::ONE);
    assert_eq!(plan.short.quantity, decimal("33"));
    assert_eq!(plan.short.base_quantity, decimal("0.99"));
    assert_eq!(plan.long.leverage, decimal("2"));
    assert_eq!(plan.short.leverage, decimal("2.5"));
    assert_eq!(plan.long.available_margin, decimal("55"));
    assert_eq!(plan.short.available_margin, decimal("42"));
    assert_eq!(plan.long.entry.unwrap().average_price, decimal("100.5"));
    assert_eq!(plan.long.entry.unwrap().impact_pct, decimal("0.5"));
    assert_eq!(plan.long.initial_margin, Some(decimal("50.25")));
    assert_eq!(plan.long.required_margin, Some(decimal("50.34975")));
    assert_eq!(plan.short.required_margin, Some(decimal("39.00402")));
    assert_eq!(plan.residual_base, decimal("0.01"));
    assert_eq!(plan.reference_price, decimal("100"));
    assert_eq!(plan.residual_usdt, Decimal::ONE);
    assert!(!plan.residual_above_limit);
    assert!(plan.long.issues.is_empty());
    assert!(plan.short.issues.is_empty());
    let events: Vec<_> = plan
        .funding_events
        .iter()
        .map(|event| (event.side, event.at, event.amount))
        .collect();
    assert_eq!(
        events,
        [
            (
                Side::Short,
                now() + TimeDelta::hours(1),
                decimal("0.019404")
            ),
            (Side::Long, now() + TimeDelta::hours(2), decimal("-0.0101")),
            (
                Side::Short,
                now() + TimeDelta::hours(3),
                decimal("0.019404")
            ),
        ]
    );
    assert_eq!(plan.funding_total, decimal("0.028708"));
    assert_eq!(plan.fees_total, Some(decimal("0.29577")));
    assert_eq!(plan.funding_after_fees, Some(decimal("-0.267062")));
}

#[test]
fn imbalance_and_zero_balances_remain_visible_at_requested_sizes() {
    let (long, mut short, mut request) = scenario();
    request.long_balance = Decimal::ZERO;
    short.available_margin = Some(Decimal::ZERO);
    short.rules.quantity_step = decimal("7");
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(plan.long.quantity, Decimal::ONE);
    assert_eq!(plan.short.quantity, decimal("28"));
    assert_eq!(plan.short.available_margin, Decimal::ZERO);
    assert_eq!(plan.residual_usdt, decimal("16"));
    assert!(plan.residual_above_limit);
    assert_eq!(plan.long.issues, [Issue::InsufficientMargin]);
    assert_eq!(plan.short.issues, [Issue::InsufficientMargin]);
}

#[test]
fn a_shorter_horizon_excludes_other_payments_and_preserves_rate_sign() {
    let (mut long, mut short, mut request) = scenario();
    long.funding.period_rate = "-0.01".parse().unwrap();
    short.funding.period_rate = "-0.02".parse().unwrap();
    request.horizon_minutes = 60;
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(plan.funding_events.len(), 1);
    assert_eq!(plan.funding_events[0].amount, decimal("-0.019404"));
    request.horizon_minutes = 120;
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(plan.funding_events[1].amount, decimal("0.0101"));
    request.horizon_minutes = 59;
    assert!(calculate(&long, &short, request)
        .unwrap()
        .funding_events
        .is_empty());
}

#[test]
fn stale_funding_and_books_identify_the_affected_leg() {
    let (mut long, mut short, request) = scenario();
    long.funding.observed_at = now() - TimeDelta::seconds(60);
    short.book.observed_at = now() - TimeDelta::seconds(10);
    assert!(calculate(&long, &short, request).is_ok());
    short.book.observed_at -= TimeDelta::milliseconds(1);
    assert_eq!(
        calculate(&long, &short, request).unwrap_err(),
        InputError::StaleBook(Side::Short),
    );
    long.funding.checked_at = now() - TimeDelta::milliseconds(60_001);
    assert_eq!(
        calculate(&long, &short, request).unwrap_err(),
        InputError::StaleFunding(Side::Long),
    );
    long.funding.checked_at = now();
    long.funding.next_at = now();
    assert_eq!(
        calculate(&long, &short, request).unwrap_err(),
        InputError::StaleFunding(Side::Long),
    );
    assert!(!QuoteBook {
        observed_at: now() + TimeDelta::milliseconds(2001),
        ..long.book
    }
    .is_fresh(now()));
}

#[test]
fn violations_of_depth_order_minimums_and_impact_are_reported() {
    let (mut long, mut short, request) = scenario();
    long.book.asks[1].price = decimal("101.1");
    long.rules.min_notional = decimal("102");
    short.rules.max_quantity = Some(decimal("25"));
    short.book.asks[0].quantity = decimal("32");
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(
        plan.long.issues,
        [Issue::BelowMinimumNotional, Issue::ImpactAboveLimit]
    );
    assert_eq!(
        plan.short.issues,
        [Issue::AboveMaximumQuantity, Issue::InsufficientExitDepth]
    );
    assert!(plan.short.required_margin.is_none());
    assert!(plan.fees_total.is_none());
    assert!(plan.funding_after_fees.is_none());
    long.book.asks[0].quantity = decimal("0.4");
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(plan.long.issues, [Issue::InsufficientEntryDepth]);
    assert!(plan.long.initial_margin.is_none());
    assert!(plan.long.entry.is_none());
}

#[test]
fn rounds_below_minimum_quantity_and_applies_global_leverage_cap() {
    let (mut long, short, mut request) = scenario();
    long.account_max_leverage = None;
    request.target_notional = decimal("9.99");
    let plan = calculate(&long, &short, request).unwrap();
    assert_eq!(plan.long.quantity, Decimal::ZERO);
    assert_eq!(plan.long.leverage, decimal("3"));
    assert_eq!(plan.long.issues, [Issue::BelowMinimumQuantity]);
    assert!(plan.long.entry.is_none());
    assert!(plan
        .funding_events
        .iter()
        .all(|event| event.side == Side::Short));
}

#[test]
fn malformed_depth_and_decimal_overflow_return_errors() {
    let (mut long, short, request) = scenario();
    long.book.asks.swap(0, 1);
    assert_eq!(
        calculate(&long, &short, request).unwrap_err(),
        InputError::InvalidMarketData(Side::Long),
    );
    long.book.asks.swap(0, 1);
    long.book.asks[0].price = decimal("100.01");
    assert_eq!(
        calculate(&long, &short, request).unwrap_err(),
        InputError::InvalidMarketData(Side::Long),
    );
    long.book.asks[0].price = decimal("100");
    long.rules.base_per_contract = Decimal::MAX;
    assert_eq!(
        calculate(&long, &short, request).unwrap_err(),
        InputError::Arithmetic,
    );
}
