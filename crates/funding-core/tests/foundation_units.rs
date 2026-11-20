use funding_core::{HourlyRatePct, PeriodRatePct, UsdtAmount, UtcInstant};

#[test]
fn explicit_units_preserve_small_and_signed_values() {
    let amount: UsdtAmount = "0.0000000000000000000000000001".parse().unwrap();
    let hourly: HourlyRatePct = "-0.0025".parse().unwrap();
    let period: PeriodRatePct = "-0.02".parse().unwrap();

    assert_eq!(amount.to_string(), "0.0000000000000000000000000001");
    assert_eq!(hourly.to_string(), "-0.0025");
    assert_eq!(period.to_string(), "-0.02");
}

#[test]
fn money_outside_exact_decimal_range_is_rejected() {
    for invalid in [
        "79228162514264337593543950336",
        "-79228162514264337593543950336",
        "0.00000000000000000000000000001",
        "NaN",
        "inf",
    ] {
        assert!(invalid.parse::<UsdtAmount>().is_err(), "{invalid}");
    }
}

#[test]
fn utc_instants_normalize_offsets_across_midnight_and_before_epoch() {
    let local: UtcInstant = "1970-01-01T02:59:59.999+03:00".parse().unwrap();
    let utc: UtcInstant = "1969-12-31T23:59:59.999Z".parse().unwrap();

    assert_eq!(local, utc);
    assert_eq!(local.timestamp_millis(), -1);
    assert!("2026-11-20T12:00:00".parse::<UtcInstant>().is_err());
}
