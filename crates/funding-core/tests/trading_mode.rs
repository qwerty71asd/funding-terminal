use funding_core::TradingMode;

#[test]
fn startup_defaults_to_paper() {
    assert_eq!(TradingMode::default(), TradingMode::Paper);
}

#[test]
fn paper_has_the_identifier_used_by_the_desktop_adapter() {
    assert_eq!(TradingMode::Paper.as_str(), "paper");
}
