//! Mini-fenêtre toujours au premier plan (MOK-70), en complément du widget natif (MOK-64).
//!
//! Fenêtre séparée (`mini.html`) dotée de sa propre capability (`capabilities/mini.json`) : elle ne
//! peut que lire ce résumé et ouvrir la fenêtre principale. Elle ne reçoit que des chiffres,
//! jamais de nom ni de chemin, quel que soit le mode confidentialité.

use std::path::Path;

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::disk_size::collect_local_drive_volumes;
use crate::models::DriveVolumeInfo;
use crate::settings::DiskAlertsConfig;
use crate::widget_summary::{self, WidgetSummary};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const MINI_WINDOW_LABEL: &str = "mini";
/// Ouverture ou fermeture de la mini-fenêtre, pour le bouton de la fenêtre principale.
const MINI_WINDOW_EVENT: &str = "mini-window-changed";
/// Nouveau résumé écrit : la mini-fenêtre relit ses chiffres.
const MINI_SUMMARY_EVENT: &str = "mini-summary-changed";
const MINI_WINDOW_SIZE: LogicalSize<f64> = LogicalSize::new(280.0, 216.0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MiniDisk {
    pub total_bytes: u64,
    pub free_bytes: u64,
    /// `true` si le volume de démarrage est sous le seuil d'alerte configuré (MOK-122).
    pub alert: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MiniScan {
    pub scanned_at_ms: u64,
    pub program_count: usize,
    pub game_count: usize,
    pub total_bytes: u64,
    pub updates_available: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MiniSummary {
    /// `None` tant qu'aucun scan n'est allé au bout.
    pub scan: Option<MiniScan>,
    pub disk: Option<MiniDisk>,
}

impl From<WidgetSummary> for MiniScan {
    fn from(summary: WidgetSummary) -> Self {
        Self {
            scanned_at_ms: summary.scanned_at_ms,
            program_count: summary.program_count,
            game_count: summary.game_count,
            total_bytes: summary.total_bytes,
            updates_available: summary.updates_available,
        }
    }
}

/// Capacité et espace libre du volume de démarrage, comme sur la page Stockage.
fn startup_disk_from(
    volumes: &[DriveVolumeInfo],
    disk_alerts: &DiskAlertsConfig,
) -> Option<MiniDisk> {
    let chosen = if cfg!(windows) {
        let system_drive = std::env::var("SystemDrive")
            .ok()
            .map(|v| v.trim().to_ascii_uppercase())
            .filter(|v| v.len() == 2 && v.ends_with(':'))
            .unwrap_or_else(|| "C:".to_string());
        volumes
            .iter()
            .find(|volume| volume.drive.eq_ignore_ascii_case(&system_drive))
            .or_else(|| volumes.first())
    } else {
        volumes.iter().find(|volume| volume.drive == "/")
    }?;
    (chosen.total_bytes > 0).then(|| MiniDisk {
        total_bytes: chosen.total_bytes,
        free_bytes: chosen.free_bytes,
        alert: disk_alerts.is_volume_below_threshold(
            &chosen.drive,
            chosen.total_bytes,
            chosen.free_bytes,
        ),
    })
}

pub fn load_summary(
    widget_dir: Option<&Path>,
    disk_alerts: &DiskAlertsConfig,
) -> (MiniSummary, Vec<DriveVolumeInfo>) {
    let volumes = collect_local_drive_volumes();
    let summary = MiniSummary {
        scan: widget_dir.and_then(widget_summary::read).map(Into::into),
        disk: startup_disk_from(&volumes, disk_alerts),
    };
    (summary, volumes)
}

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(MINI_WINDOW_LABEL).is_some()
}

/// Prévient la mini-fenêtre, si elle est ouverte, que le résumé a changé.
pub fn notify_summary_changed(app: &AppHandle) {
    let _ = app.emit_to(MINI_WINDOW_LABEL, MINI_SUMMARY_EVENT, ());
}

/// Ouvre la mini-fenêtre, ou la ferme si elle est déjà ouverte. Renvoie le nouvel état.
pub fn toggle(app: &AppHandle) -> Result<bool, String> {
    if let Some(window) = app.get_webview_window(MINI_WINDOW_LABEL) {
        window
            .close()
            .map_err(|e| format!("Fermeture de la mini-fenêtre : {e}"))?;
        return Ok(false);
    }

    let builder =
        WebviewWindowBuilder::new(app, MINI_WINDOW_LABEL, WebviewUrl::App("mini.html".into()))
            .title("Mokuro – Mini-fenêtre")
            .inner_size(MINI_WINDOW_SIZE.width, MINI_WINDOW_SIZE.height)
            .resizable(false)
            .maximizable(false)
            .minimizable(false)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true);

    // Barre de titre fondue dans le contenu : coins arrondis, ombre et bouton de fermeture
    // natifs, sans l'API privée qu'exigerait une fenêtre transparente.
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .accept_first_mouse(true);

    let window = builder
        .build()
        .map_err(|e| format!("Ouverture de la mini-fenêtre : {e}"))?;
    // La position est restaurée par le plugin window-state ; la taille, elle, est imposée.
    let _ = window.set_size(MINI_WINDOW_SIZE);
    #[cfg(target_os = "macos")]
    keep_out_of_full_screen_spaces(&window);

    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            let _ = handle.emit_to(MAIN_WINDOW_LABEL, MINI_WINDOW_EVENT, false);
        }
    });
    let _ = app.emit_to(MAIN_WINDOW_LABEL, MINI_WINDOW_EVENT, true);
    Ok(true)
}

/// La mini-fenêtre suit l'utilisateur sur tous ses bureaux, mais ne couvre pas une application en
/// plein écran (MOK-72). Écrit explicitement : sans cela, AppKit choisit selon la fenêtre.
#[cfg(target_os = "macos")]
fn keep_out_of_full_screen_spaces(window: &tauri::WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior};

    let target = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(pointer) = target.ns_window() else {
            return;
        };
        // SAFETY : `ns_window` renvoie la NSWindow de `target`, encore vivante ici, et AppKit
        // n'est appelé que depuis le thread principal.
        let Some(ns_window) = (unsafe { pointer.cast::<NSWindow>().as_ref() }) else {
            return;
        };
        // AppKit n'accepte qu'un seul des trois réglages de plein écran à la fois.
        let others = ns_window.collectionBehavior()
            & !(NSWindowCollectionBehavior::FullScreenPrimary
                | NSWindowCollectionBehavior::FullScreenAuxiliary);
        ns_window.setCollectionBehavior(others | NSWindowCollectionBehavior::FullScreenNone);
    });
}

/// Ramène la fenêtre principale au premier plan, en la recréant si elle a été fermée
/// pendant que la mini-fenêtre restait ouverte.
pub fn show_main_window(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(MAIN_WINDOW_LABEL) {
        Some(window) => window,
        None => {
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == MAIN_WINDOW_LABEL)
                .ok_or_else(|| "Fenêtre principale absente de la configuration.".to_string())?;
            WebviewWindowBuilder::from_config(app, config)
                .and_then(WebviewWindowBuilder::build)
                .map_err(|e| format!("Ouverture de la fenêtre principale : {e}"))?
        }
    };
    let _ = window.unminimize();
    window
        .show()
        .and_then(|()| window.set_focus())
        .map_err(|e| format!("Affichage de la fenêtre principale : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget_summary::{LargestItem, WIDGET_SCHEMA_VERSION};

    #[test]
    fn never_exposes_names_to_the_mini_window() {
        let widget = WidgetSummary {
            schema_version: WIDGET_SCHEMA_VERSION,
            scanned_at_ms: 1_700_000_000_000,
            item_count: 3,
            program_count: 2,
            game_count: 1,
            total_bytes: 900,
            games_bytes: 500,
            largest: vec![LargestItem {
                name: "Application secrète".to_string(),
                size_bytes: 500,
                kind: "game".to_string(),
            }],
            updates_available: Some(4),
        };
        let summary = MiniSummary {
            scan: Some(widget.into()),
            disk: None,
        };

        let json = serde_json::to_string(&summary).unwrap();
        assert!(!json.contains("secrète"));
        assert!(!json.contains("largest"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            serde_json::json!({
                "scan": {
                    "scannedAtMs": 1_700_000_000_000_u64,
                    "programCount": 2,
                    "gameCount": 1,
                    "totalBytes": 900,
                    "updatesAvailable": 4
                },
                "disk": null
            })
        );
    }

    #[test]
    fn without_a_finished_scan_only_the_disk_is_reported() {
        assert!(
            load_summary(None, &DiskAlertsConfig::default())
                .0
                .scan
                .is_none()
        );
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn reads_the_startup_volume() {
        let volumes = collect_local_drive_volumes();
        let disk =
            startup_disk_from(&volumes, &DiskAlertsConfig::default()).expect("volume de démarrage");
        assert!(disk.free_bytes > 0 && disk.free_bytes <= disk.total_bytes);
    }

    /// La mini-fenêtre n'a droit qu'à ses deux commandes, et la fenêtre principale garde les siennes.
    #[test]
    fn mini_window_capability_stays_minimal() {
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/mini.json")).unwrap();
        assert_eq!(capability["windows"], serde_json::json!(["mini"]));
        let commands: Vec<&str> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .filter(|p| !p.starts_with("core:"))
            .collect();
        assert_eq!(
            commands,
            ["allow-get-mini-summary", "allow-show-main-window"]
        );
    }
}
