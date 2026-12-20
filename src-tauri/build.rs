fn main() {
    let app_manifest = tauri_build::AppManifest::new().commands(&[
        "get_app_info",
        "get_settings",
        "add_portable_dir",
        "remove_portable_dir",
        "set_privacy_mode",
        "export_anonymized_inventory",
        "get_cached_inventory",
        "scan_installed_programs",
        "open_item_location",
        "inspect_item_uninstall",
        "execute_item_uninstall",
        "get_item_footprint",
        "get_game_saves",
        "archive_game_saves",
        "restore_game_saves",
        "scan_orphan_leftovers",
        "cancel_orphan_scan",
        "open_orphan_location",
        "archive_orphan_leftover",
        "trash_orphan_leftover",
        "verify_item_signature",
        "measure_item_size_full",
        "check_package_updates",
        "upgrade_package",
        "cancel_package_upgrade",
        "open_package_upgrade_log",
        "read_temperatures",
        "discover_installed_packages",
        "list_scan_history",
        "get_scan_history_snapshot",
    ]);

    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app_manifest))
        .expect("failed to run tauri-build");
}
