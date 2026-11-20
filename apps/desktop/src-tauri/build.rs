fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&["trading_mode"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("failed to prepare desktop application");
}
