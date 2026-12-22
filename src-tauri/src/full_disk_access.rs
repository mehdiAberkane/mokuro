//! « Accès complet au disque » de macOS (MOK-55).
//!
//! macOS n'offre aucune boîte de dialogue pour ce droit : l'utilisateur l'ajoute lui-même dans
//! Réglages Système. Sans lui, une partie de `~/Library` est illisible et les tailles seraient
//! sous-estimées. La détection liste un dossier que seul ce droit ouvre : macOS refuse alors
//! sans rien afficher.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FullDiskAccess {
    /// Système sans cette notion (Windows, Linux).
    NotApplicable,
    Granted,
    Denied,
    /// Aucun dossier témoin sur ce Mac : traité comme non accordé, sans bandeau.
    Unknown,
}

impl FullDiskAccess {
    /// Vrai si les données des autres applications se lisent sans demande de macOS.
    pub fn can_read_protected(self) -> bool {
        matches!(self, Self::NotApplicable | Self::Granted)
    }
}

/// Dossiers de `~/Library` lisibles seulement avec l'accès complet au disque.
#[cfg(target_os = "macos")]
const WITNESSES: [&str; 4] = [
    "Safari",
    "Mail",
    "Messages",
    "Application Support/com.apple.TCC",
];

#[cfg(target_os = "macos")]
const SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

/// Conclusion tirée d'un essai de lecture, `None` si le témoin ne prouve rien.
/// `EPERM` vient de la protection de macOS ; `EACCES`, de simples droits Unix.
#[cfg(target_os = "macos")]
fn conclude(attempt: Result<(), std::io::Error>) -> Option<FullDiskAccess> {
    const EPERM: i32 = 1;
    match attempt {
        Ok(()) => Some(FullDiskAccess::Granted),
        Err(e) if e.raw_os_error() == Some(EPERM) => Some(FullDiskAccess::Denied),
        Err(_) => None,
    }
}

#[cfg(target_os = "macos")]
fn detect_in(library: &std::path::Path) -> FullDiskAccess {
    WITNESSES
        .iter()
        .find_map(|name| conclude(std::fs::read_dir(library.join(name)).map(drop)))
        .unwrap_or(FullDiskAccess::Unknown)
}

#[cfg(target_os = "macos")]
pub fn detect() -> FullDiskAccess {
    match std::env::var("HOME") {
        Ok(home) if home.starts_with('/') => {
            detect_in(&std::path::Path::new(&home).join("Library"))
        }
        _ => FullDiskAccess::Unknown,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn detect() -> FullDiskAccess {
    FullDiskAccess::NotApplicable
}

/// Ouvre la page « Accès complet au disque » de Réglages Système (adresse fixe, sans shell).
#[cfg(target_os = "macos")]
pub fn open_settings() -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg(SETTINGS_URL)
        .current_dir("/")
        .status()
        .map_err(|e| format!("Impossible d'ouvrir Réglages Système : {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Impossible d'ouvrir Réglages Système.".to_string())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn open_settings() -> Result<(), String> {
    Err("Ce réglage n'existe que sur macOS.".to_string())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::io::Error;

    #[test]
    fn only_eperm_means_denied() {
        assert_eq!(conclude(Ok(())), Some(FullDiskAccess::Granted));
        assert_eq!(
            conclude(Err(Error::from_raw_os_error(1))),
            Some(FullDiskAccess::Denied)
        );
        // EACCES (droits Unix) et ENOENT (dossier absent) ne prouvent rien.
        assert_eq!(conclude(Err(Error::from_raw_os_error(13))), None);
        assert_eq!(conclude(Err(Error::from_raw_os_error(2))), None);
    }

    #[test]
    fn uses_the_first_witness_present() {
        let library = std::env::temp_dir().join(format!("mokuro_fda_{}", std::process::id()));
        std::fs::create_dir_all(&library).unwrap();
        let without = detect_in(&library);
        std::fs::create_dir_all(library.join("Mail")).unwrap();
        let with = detect_in(&library);
        let _ = std::fs::remove_dir_all(&library);
        assert_eq!(without, FullDiskAccess::Unknown);
        assert!(!without.can_read_protected());
        assert_eq!(with, FullDiskAccess::Granted);
    }
}
