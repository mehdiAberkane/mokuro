//! Abstraction des gestionnaires de paquets (MOK-45).
//!
//! Les commandes IPC (`check_package_updates`, `upgrade_package`, `discover_installed_packages`)
//! passent par ce trait ; chaque rapport indique le gestionnaire qui l'a produit (`manager`).
//! Implémentations : `Winget` (Windows) et `Homebrew` (macOS, `homebrew.rs`).

use std::sync::atomic::AtomicBool;

use serde::Serialize;

use crate::models::InstalledItem;
use crate::reinstall_pack::{PackageDiscoveryReport, run_winget_export_discovery};
use crate::security_updates::{
    PackageUpdatesReport, PackageUpgradeResult, is_valid_winget_id, run_winget_package_upgrade,
    run_winget_package_upgrade_with_options, run_winget_updates_check,
};

/// Gestionnaire de paquets, sérialisé en minuscules (`"winget"`, `"homebrew"`).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PackageManagerKind {
    Winget,
    Homebrew,
}

/// Opérations communes à tous les gestionnaires de paquets.
pub trait PackageManager: Send + Sync {
    fn kind(&self) -> PackageManagerKind;
    /// Valide strictement un identifiant de paquet avant tout appel au gestionnaire.
    fn is_valid_package_id(&self, id: &str) -> bool;
    /// Liste les mises à jour disponibles, croisées avec l'inventaire.
    fn check_updates(&self, installed: &[InstalledItem]) -> PackageUpdatesReport;
    /// Met à jour un paquet déjà validé contre le dernier rapport.
    fn upgrade(&self, package_id: &str) -> Result<PackageUpgradeResult, String>;
    /// Met à jour un paquet avec acceptation explicite des accords et annulation (MOK-34).
    fn upgrade_with_options(
        &self,
        package_id: &str,
        _accept_agreements: bool,
        _cancel: &AtomicBool,
    ) -> Result<PackageUpgradeResult, String> {
        self.upgrade(package_id)
    }
    /// Liste les paquets installés (pour le pack de réinstallation).
    fn discover_installed(&self, installed: &[InstalledItem]) -> PackageDiscoveryReport;
}

/// winget (Windows).
pub struct Winget;

impl PackageManager for Winget {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Winget
    }

    fn is_valid_package_id(&self, id: &str) -> bool {
        is_valid_winget_id(id)
    }

    fn check_updates(&self, installed: &[InstalledItem]) -> PackageUpdatesReport {
        run_winget_updates_check(installed)
    }

    fn upgrade(&self, package_id: &str) -> Result<PackageUpgradeResult, String> {
        if !self.is_valid_package_id(package_id) {
            return Err(format!("Identifiant de paquet refusé : {package_id}"));
        }
        run_winget_package_upgrade(package_id)
    }

    fn upgrade_with_options(
        &self,
        package_id: &str,
        accept_agreements: bool,
        cancel: &AtomicBool,
    ) -> Result<PackageUpgradeResult, String> {
        if !self.is_valid_package_id(package_id) {
            return Err(format!("Identifiant de paquet refusé : {package_id}"));
        }
        run_winget_package_upgrade_with_options(package_id, accept_agreements, cancel)
    }

    fn discover_installed(&self, installed: &[InstalledItem]) -> PackageDiscoveryReport {
        run_winget_export_discovery(installed)
    }
}

/// Gestionnaire de paquets de la plateforme courante.
#[cfg(target_os = "macos")]
pub fn system_package_manager() -> &'static dyn PackageManager {
    &crate::homebrew::Homebrew
}

/// Gestionnaire de paquets de la plateforme courante.
#[cfg(not(target_os = "macos"))]
pub fn system_package_manager() -> &'static dyn PackageManager {
    &Winget
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_serialize_in_lowercase_and_winget_validates_ids() {
        assert_eq!(
            serde_json::to_string(&PackageManagerKind::Winget).unwrap(),
            "\"winget\""
        );
        assert_eq!(
            serde_json::to_string(&PackageManagerKind::Homebrew).unwrap(),
            "\"homebrew\""
        );
        let manager = &Winget;
        assert_eq!(manager.kind(), PackageManagerKind::Winget);
        assert!(manager.is_valid_package_id("7zip.7zip"));
        assert!(!manager.is_valid_package_id("--force"));
        assert!(manager.upgrade("bad id; rm").is_err());
        let expected = if cfg!(target_os = "macos") {
            PackageManagerKind::Homebrew
        } else {
            PackageManagerKind::Winget
        };
        assert_eq!(system_package_manager().kind(), expected);
    }

    #[cfg(not(windows))]
    #[test]
    fn reports_name_their_manager_even_when_unavailable() {
        let report = Winget.check_updates(&[]);
        assert_eq!(report.manager, PackageManagerKind::Winget);
        assert!(!report.manager_available);
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["manager"], "winget");
        assert_eq!(json["managerAvailable"], false);
        let discovery = Winget.discover_installed(&[]);
        assert_eq!(discovery.manager, PackageManagerKind::Winget);
    }
}
