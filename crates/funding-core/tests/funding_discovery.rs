use funding_core::{
    market::{
        parse_funding_snapshot, ContractBinding, ContractKind, FundingSnapshot, PerpetualSpec,
        StaleReason, Venue,
    },
    UtcInstant,
};
use rust_decimal::Decimal;
use serde_json::{json, Value};

const EXAMPLE: &str = include_str!("fixtures/funding_rates.json");
const BOTH: &[Venue] = &[Venue::Bybit, Venue::Okx];

fn now() -> UtcInstant {
    "2026-11-20T10:00:00Z".parse().unwrap()
}

fn catalog() -> [ContractBinding<'static>; 2] {
    let spec = PerpetualSpec {
        underlying_id: "bitcoin",
        quote: "USDT",
        settlement: "USDT",
        kind: ContractKind::Linear,
        price_unit_multiplier: Decimal::ONE,
    };
    [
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
    ]
}

fn example() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

fn parse(value: &Value) -> FundingSnapshot {
    parse_funding_snapshot(&serde_json::to_vec(value).unwrap()).unwrap()
}

#[test]
fn example_pairs_known_perpetuals_and_keeps_both_schedules() {
    let snapshot = parse_funding_snapshot(EXAMPLE.as_bytes()).unwrap();
    let bindings = catalog();
    let candidates = snapshot.candidates(BOTH, &bindings, now());
    let [pair] = candidates.as_slice() else {
        panic!("expected exactly one pair");
    };
    assert_eq!(pair.long.venue, "bybit_futures");
    assert_eq!(pair.short.venue, "okx_futures");
    assert_eq!(pair.spread_1h_pct.to_string(), "0.004");
    assert_eq!(pair.long.interval_h, 8);
    assert_eq!(pair.short.interval_h, 4);
    assert_eq!(
        pair.long.next_funding.to_rfc3339(),
        "2026-11-20T16:00:00+00:00"
    );
    assert_eq!(
        pair.short.next_funding.to_rfc3339(),
        "2026-11-20T12:00:00+00:00"
    );
    assert!(!pair.stale);
    assert!(snapshot.candidates(&[], &bindings, now()).is_empty());
    assert!(snapshot.candidates(BOTH, &[], now()).is_empty());
    assert!(snapshot
        .candidates(&[Venue::Bybit], &bindings, now())
        .is_empty());
}

#[test]
fn incompatible_or_ambiguous_catalog_entries_never_form_a_pair() {
    let snapshot = parse(&example());
    let [bybit, okx] = catalog();
    let mismatches = [
        PerpetualSpec {
            underlying_id: "other-btc",
            ..okx.spec.clone()
        },
        PerpetualSpec {
            price_unit_multiplier: 1000u32.into(),
            ..okx.spec.clone()
        },
        PerpetualSpec {
            settlement: "BTC",
            ..okx.spec.clone()
        },
        PerpetualSpec {
            quote: "EUR",
            ..okx.spec.clone()
        },
        PerpetualSpec {
            kind: ContractKind::Inverse,
            ..okx.spec.clone()
        },
    ];
    for spec in mismatches {
        let bindings = [
            bybit.clone(),
            ContractBinding {
                spec,
                ..okx.clone()
            },
        ];
        assert!(snapshot.candidates(BOTH, &bindings, now()).is_empty());
    }
    let changed = ContractBinding {
        exchange_instrument: "BTC-USD-SWAP",
        ..okx.clone()
    };
    assert!(snapshot
        .candidates(BOTH, &[bybit, okx, changed], now())
        .is_empty());
}

#[test]
fn elapsed_settlement_and_stale_future_or_old_timestamps_are_flagged() {
    let mut snapshot = parse(&example());
    let boundary = snapshot.data_freshness + chrono::TimeDelta::seconds(120);
    assert!(!snapshot.is_stale(boundary));
    assert!(snapshot.is_stale(boundary + chrono::TimeDelta::milliseconds(1)));
    assert!(snapshot.is_stale(snapshot.data_freshness - chrono::TimeDelta::seconds(1)));

    snapshot.rates[0].next_funding = now();
    assert!(snapshot.rate_is_stale(&snapshot.rates[0], now()));
    assert_eq!(
        snapshot.rate_stale_reason(&snapshot.rates[0], now()),
        Some(StaleReason::FundingPassed)
    );
    assert!(snapshot.candidates(BOTH, &catalog(), now())[0].stale);
    assert!(!snapshot.rate_is_stale(&snapshot.rates[1], now()));
    snapshot.rates[1].updated_at = now() - chrono::TimeDelta::hours(1);
    assert!(snapshot.rate_is_stale(&snapshot.rates[1], now()));
}

#[test]
fn basic_rate_can_cross_its_age_limit_while_the_snapshot_is_fresh() {
    let mut snapshot = parse(&example());
    snapshot.plan = "BASIC".into();
    snapshot.delay_s = 900;
    let now = now();
    snapshot.data_freshness = now - chrono::TimeDelta::seconds(37);
    snapshot.rates[0].updated_at = now - chrono::TimeDelta::seconds(961);
    assert_eq!(snapshot.stale_reason(now), None);
    assert_eq!(
        snapshot.rate_stale_reason(&snapshot.rates[0], now),
        Some(StaleReason::TooOld)
    );
    assert_eq!(
        snapshot.rate_stale_reason(&snapshot.rates[0], now - chrono::TimeDelta::seconds(1)),
        None
    );
    snapshot.data_freshness = now - chrono::TimeDelta::seconds(961);
    assert_eq!(snapshot.stale_reason(now), Some(StaleReason::TooOld));
    assert_eq!(
        snapshot.rate_stale_reason(&snapshot.rates[1], now),
        Some(StaleReason::SnapshotStale)
    );
    snapshot.rates[1].updated_at = now + chrono::TimeDelta::seconds(1);
    assert_eq!(
        snapshot.rate_stale_reason(&snapshot.rates[1], now),
        Some(StaleReason::FutureTimestamp)
    );
}

#[test]
fn numeric_tokens_preserve_exact_precision_including_scientific_notation() {
    for (token, expected) in [
        (
            "79228162514264337593543950335",
            "79228162514264337593543950335",
        ),
        (
            "1234567890123456789012345678e-28",
            "0.1234567890123456789012345678",
        ),
        ("-1e-28", "-0.0000000000000000000000000001"),
        ("1.2345000e2", "123.45"),
    ] {
        let body = EXAMPLE.replace("-0.00125", token);
        let snapshot = parse_funding_snapshot(body.as_bytes()).unwrap();
        assert_eq!(snapshot.rates[0].rate_1h_pct.to_string(), expected);
    }
    for token in [
        "1e-29",
        "1.2345678901234567890123456789e-1",
        "79228162514264337593543950336",
        "null",
        "\"0.12\"",
    ] {
        let snapshot =
            parse_funding_snapshot(EXAMPLE.replace("-0.00125", token).as_bytes()).unwrap();
        assert_eq!(snapshot.rejected_rows, 1, "{token}");
        assert_eq!(snapshot.rates[0].venue, "okx_futures");
    }
}

#[test]
fn invalid_metadata_fails_and_malformed_rows_are_isolated() {
    for (field, value) in [
        ("plan", json!("")),
        ("delay_s", json!(-1)),
        ("data_freshness_ts", json!(1795168770i64)),
        ("rates", json!(null)),
    ] {
        let mut body = example();
        body[field] = value;
        assert!(parse_funding_snapshot(&serde_json::to_vec(&body).unwrap()).is_err());
    }
    let mut body = example();
    let valid = body["rates"][0].clone();
    body["rates"] = json!([]);
    assert!(parse(&body).rates.is_empty());
    let mut malformed = valid.clone();
    malformed.as_object_mut().unwrap().remove("next_funding_ts");
    body["rates"] = json!([malformed, null]);
    assert!(parse_funding_snapshot(&serde_json::to_vec(&body).unwrap()).is_err());
    body["rates"].as_array_mut().unwrap().push(valid);
    assert_eq!(parse(&body).rejected_rows, 2);
}

#[test]
fn newest_unambiguous_row_wins_in_any_order_and_conflicts_are_isolated() {
    let mut body = example();
    let a = body["rates"][0].clone();
    let mut conflicting = a.clone();
    conflicting["rate_1h_pct"] = json!(0.3);
    body["rates"] = json!([a, conflicting, a]);
    assert!(parse_funding_snapshot(&serde_json::to_vec(&body).unwrap()).is_err());
    let mut unrelated = a.clone();
    unrelated["coin"] = json!("ETH");
    body["rates"].as_array_mut().unwrap().push(unrelated);
    let mixed = parse(&body);
    assert_eq!(mixed.rates.len(), 1);
    assert_eq!(mixed.rates[0].coin, "ETH");
    assert_eq!(mixed.rejected_rows, 3);
    let mut newer = a.clone();
    newer["updated_ts"] = json!(1795168771000i64);
    body["rates"] = json!([a, newer, conflicting, newer]);
    let first = parse(&body);
    body["rates"].as_array_mut().unwrap().reverse();
    assert_eq!(first, parse(&body));
    assert_eq!(first.rejected_rows, 3);
    assert_eq!(first.rates[0].updated_at.timestamp_millis(), 1795168771000);
}

#[test]
fn equal_rates_unknown_sources_and_unrepresentable_spreads_are_not_candidates() {
    let equal = EXAMPLE.replace("-0.00125", "0.00275");
    let unknown = EXAMPLE.replace("okx_futures", "other_futures");
    let too_precise = EXAMPLE
        .replace("-0.00125", "-1e-28")
        .replace("0.00275", "79228162514264337593543950335");
    for body in [equal, unknown, too_precise] {
        let snapshot = parse_funding_snapshot(body.as_bytes()).unwrap();
        assert_eq!(snapshot.rates.len(), 2);
        assert!(snapshot.candidates(BOTH, &catalog(), now()).is_empty());
    }
}

#[test]
fn directions_follow_rates_and_ambiguous_aliases_cannot_duplicate_a_leg() {
    let mut body = example();
    body["rates"][0]["rate_1h_pct"] = json!(0.25);
    let snapshot = parse(&body);
    let [bybit, okx] = catalog();
    let candidates = snapshot.candidates(BOTH, &[bybit.clone(), okx.clone()], now());
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].long.venue, "okx_futures");
    assert_eq!(candidates[0].short.venue, "bybit_futures");
    assert_eq!(candidates[0].spread_1h_pct.to_string(), "0.24725");

    let mut alias = body["rates"][0].clone();
    alias["coin"] = json!("XBT");
    body["rates"].as_array_mut().unwrap().push(alias);
    let bindings = [
        ContractBinding {
            source_coin: "XBT",
            ..bybit.clone()
        },
        bybit,
        okx,
    ];
    assert!(parse(&body).candidates(BOTH, &bindings, now()).is_empty());
}
