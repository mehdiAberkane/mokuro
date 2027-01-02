//! Zone de notification (Windows) / barre de menus (macOS) et exécution discrète (MOK-123).
//!
//! - Menu tray : Ouvrir Mokuro, Mini-fenêtre, Relancer un scan, Mises à jour en attente, Quitter.
//! - Option « Fermer la fenêtre garde Mokuro actif » (masque la fenêtre principale au lieu de quitter).
//! - Option « Démarrer réduit » (`--minimized` passé par le démarrage automatique).
//! - Option « Scan quotidien en arrière-plan » : au plus un point par 24 h dans l'historique sans
//!   ouvrir la fenêtre.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

use crate::mini_window;
use crate::settings::MokuroSettings;

pub const TRAY_ID: &str = "mokuro-tray";
pub const TRAY_NAVIGATE_EVENT: &str = "tray:navigate";
pub const TRAY_RESCAN_EVENT: &str = "tray:rescan";
pub const ARG_MINIMIZED: &str = "--minimized";
pub const DAILY_SCAN_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;

const MENU_OPEN: &str = "tray-open";
const MENU_MINI: &str = "tray-mini";
const MENU_SCAN: &str = "tray-scan";
const MENU_UPDATES: &str = "tray-updates";
const MENU_QUIT: &str = "tray-quit";

/// État partagé du mode discret (lu depuis `on_window_event`, le menu tray et le thread quotidien).
pub struct TrayRuntimeState {
    quitting: AtomicBool,
    tray_enabled: AtomicBool,
    close_to_tray: AtomicBool,
    daily_scan_enabled: AtomicBool,
    pending_updates: AtomicUsize,
}

impl Default for TrayRuntimeState {
    fn default() -> Self {
        Self {
            quitting: AtomicBool::new(false),
            tray_enabled: AtomicBool::new(true),
            close_to_tray: AtomicBool::new(false),
            daily_scan_enabled: AtomicBool::new(false),
            pending_updates: AtomicUsize::new(0),
        }
    }
}

impl TrayRuntimeState {
    pub fn apply_settings(&self, settings: &MokuroSettings) {
        self.tray_enabled
            .store(settings.tray_icon_enabled, Ordering::Relaxed);
        self.close_to_tray
            .store(settings.close_to_tray, Ordering::Relaxed);
        self.daily_scan_enabled
            .store(settings.daily_background_scan, Ordering::Relaxed);
    }

    pub fn mark_quitting(&self) {
        self.quitting.store(true, Ordering::Relaxed);
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::Relaxed)
    }

    pub fn tray_enabled(&self) -> bool {
        self.tray_enabled.load(Ordering::Relaxed)
    }

    pub fn close_to_tray(&self) -> bool {
        self.close_to_tray.load(Ordering::Relaxed)
    }

    pub fn daily_scan_enabled(&self) -> bool {
        self.daily_scan_enabled.load(Ordering::Relaxed)
    }

    pub fn set_pending_updates(&self, count: usize) {
        self.pending_updates.store(count, Ordering::Relaxed);
    }

    pub fn pending_updates(&self) -> usize {
        self.pending_updates.load(Ordering::Relaxed)
    }
}

/// Indique si Mokuro a été lancé avec l'argument `--minimized` (démarrage automatique discret).
pub fn is_minimized_launch_arg<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter().any(|a| a.as_ref() == ARG_MINIMIZED)
}

/// Indique s'il est temps d'enregistrer un nouveau point quotidien dans l'historique (>= 24 h).
pub fn should_run_daily_scan(last_scan_ms: Option<u64>, now_ms: u64) -> bool {
    match last_scan_ms {
        None => true,
        Some(last) => now_ms.saturating_sub(last) >= DAILY_SCAN_INTERVAL_MS,
    }
}

/// Libellé de l'entrée « Mises à jour en attente » dans le menu tray.
pub fn updates_menu_label(pending_updates: usize) -> String {
    if pending_updates > 0 {
        format!("Mises à jour en attente ({pending_updates})")
    } else {
        "Mises à jour en attente".to_string()
    }
}

fn build_tray_menu(app: &AppHandle, pending_updates: usize) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, MENU_OPEN, "Ouvrir Mokuro", true, None::<&str>)?;
    let mini = MenuItem::with_id(app, MENU_MINI, "Mini-fenêtre", true, None::<&str>)?;
    let scan = MenuItem::with_id(app, MENU_SCAN, "Relancer un scan", true, None::<&str>)?;
    let updates_label = updates_menu_label(pending_updates);
    let updates = MenuItem::with_id(app, MENU_UPDATES, &updates_label, true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quitter", true, None::<&str>)?;
    Menu::with_items(app, &[&open, &mini, &scan, &updates, &sep, &quit])
}

/// Crée, met à jour ou masque l'icône de zone de notification / barre de menus selon les réglages.
pub fn sync_tray_icon(app: &AppHandle) -> Result<(), String> {
    let runtime = app.state::<TrayRuntimeState>();
    let enabled = runtime.tray_enabled();
    let pending = runtime.pending_updates();

    if let Some(existing) = app.tray_by_id(TRAY_ID) {
        if enabled {
            let menu = build_tray_menu(app, pending)
                .map_err(|e| format!("Impossible de construire le menu tray : {e}"))?;
            existing
                .set_menu(Some(menu))
                .map_err(|e| format!("Impossible de mettre à jour le menu tray : {e}"))?;
        }
        existing
            .set_visible(enabled)
            .map_err(|e| format!("Impossible de modifier la visibilité de l'icône tray : {e}"))?;
        return Ok(());
    }

    if !enabled {
        return Ok(());
    }

    let menu = build_tray_menu(app, pending)
        .map_err(|e| format!("Impossible de construire le menu tray : {e}"))?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Mokuro")
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_OPEN => {
                let _ = mini_window::show_main_window(app);
            }
            MENU_MINI => {
                let _ = mini_window::toggle(app);
            }
            MENU_SCAN => {
                let _ = app.emit(TRAY_RESCAN_EVENT, ());
            }
            MENU_UPDATES => {
                let _ = mini_window::show_main_window(app);
                let _ = app.emit(TRAY_NAVIGATE_EVENT, "updates");
            }
            MENU_QUIT => {
                app.state::<TrayRuntimeState>().mark_quitting();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = mini_window::show_main_window(tray.app_handle());
                }
                #[cfg(target_os = "macos")]
                {
                    let _ = tray;
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder
        .build(app)
        .map_err(|e| format!("Impossible de créer l'icône de zone de notification : {e}"))?;
    Ok(())
}

/// Intercepte la fermeture de la fenêtre principale lorsque « fermer garde Mokuro actif » est activé.
pub fn handle_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        let runtime = window.app_handle().state::<TrayRuntimeState>();
        if !runtime.is_quitting() && runtime.close_to_tray() && runtime.tray_enabled() {
            api.prevent_close();
            let _ = window.hide();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_minimized_cli_argument() {
        assert!(!is_minimized_launch_arg(["mokuro.exe"]));
        assert!(is_minimized_launch_arg(["mokuro.exe", "--minimized"]));
        assert!(!is_minimized_launch_arg(["mokuro.exe", "--other"]));
    }

    #[test]
    fn evaluates_daily_scan_schedule() {
        let day = DAILY_SCAN_INTERVAL_MS;
        assert!(should_run_daily_scan(None, 10_000));
        assert!(!should_run_daily_scan(Some(10_000), 10_000 + day - 1));
        assert!(should_run_daily_scan(Some(10_000), 10_000 + day));
        assert!(should_run_daily_scan(Some(10_000), 10_000 + day + 5_000));
    }

    #[test]
    fn formats_updates_menu_label() {
        assert_eq!(updates_menu_label(0), "Mises à jour en attente");
        assert_eq!(updates_menu_label(3), "Mises à jour en attente (3)");
    }
}
