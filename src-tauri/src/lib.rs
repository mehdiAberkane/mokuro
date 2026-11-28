pub mod models;
pub mod scanners;

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use models::InventorySnapshot;
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub platform: String,
}

fn build_app_info() -> AppInfo {
    AppInfo {
        name: env!("CARGO_PKG_NAME").to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS.to_string(),
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[tauri::command]
fn get_app_info() -> AppInfo {
    build_app_info()
}

#[tauri::command]
async fn scan_installed_programs() -> Result<InventorySnapshot, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let start = Instant::now();
        let items = scanners::registry::scan_windows_registry();
        let scan_duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

        InventorySnapshot {
            items,
            scanned_at_ms: now_unix_ms(),
            scan_duration_ms,
        }
    })
    .await
    .map_err(|err| format!("Échec de la tâche de scan : {err}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            scan_installed_programs
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_info_returns_package_metadata() {
        let info = build_app_info();
        assert_eq!(info.name, "mokuro");
        assert!(!info.version.is_empty());
        assert!(!info.platform.is_empty());
    }
}
