fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&[
        "trading_mode",
        "profile_name",
        "save_profile_name",
        "hookscreener_key_configured",
        "save_hookscreener_key",
        "refresh_funding",
        "funding_snapshot",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to prepare desktop application");
}
