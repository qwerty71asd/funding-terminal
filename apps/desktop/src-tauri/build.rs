fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&[
        "trading_mode",
        "hookscreener_key_configured",
        "save_hookscreener_key",
        "refresh_funding",
        "funding_snapshot",
        "exchange_accounts",
        "create_exchange_account",
        "reconfigure_exchange_account",
        "save_exchange_credentials",
        "verify_exchange_credentials",
        "check_exchange_account",
        "disconnect_exchange_account",
        "refresh_exchange_catalog",
        "open_trade_calculator",
        "calculate_trade",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to prepare desktop application");
}
