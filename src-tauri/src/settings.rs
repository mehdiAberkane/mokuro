use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fs_guard::is_safe_scannable_dir;
use crate::models::normalize_path;

pub const MAX_CUSTOM_PORTABLE_DIRS: usize = 32;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MokuroSettings {
    #[serde(default)]
    pub custom_portable_dirs: Vec<String>,
    #[serde(default)]
    pub privacy_mode: bool,
    /// Affiche l'icône dans la zone de notification (Windows) ou la barre de menus (macOS) (MOK-123).
    #[serde(default = "default_true")]
    pub tray_icon_enabled: bool,
    /// Fermer la fenêtre principale la masque en arrière-plan au lieu de quitter Mokuro (MOK-123).
    #[serde(default)]
    pub close_to_tray: bool,
    /// Lance Mokuro réduit (sans ouvrir la fenêtre), utilisé par le démarrage automatique (MOK-123).
    #[serde(default)]
    pub start_minimized: bool,
    /// Effectue au plus un scan silencieux par jour en arrière-plan pour alimenter l'historique (MOK-123).
    #[serde(default)]
    pub daily_background_scan: bool,
}

impl Default for MokuroSettings {
    fn default() -> Self {
        Self {
            custom_portable_dirs: Vec::new(),
            privacy_mode: false,
            tray_icon_enabled: true,
            close_to_tray: false,
            start_minimized: false,
            daily_background_scan: false,
        }
    }
}

impl MokuroSettings {
    pub fn load_from_path(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&content).unwrap_or_default()
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Impossible de créer le dossier de configuration : {e}"))?;
        }

        let payload = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("Impossible de sérialiser les paramètres : {e}"))?;

        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &payload)
            .map_err(|e| format!("Impossible d'écrire les paramètres : {e}"))?;

        if fs::rename(&tmp, path).is_err() {
            fs::copy(&tmp, path)
                .map_err(|e| format!("Impossible de mettre à jour les paramètres : {e}"))?;
            let _ = fs::remove_file(&tmp);
        }

        Ok(())
    }

    /// Valide et ajoute un dossier personnalisé pour le scan d'applications portables.
    pub fn add_portable_dir(&mut self, raw_path: &str) -> Result<(), String> {
        if self.custom_portable_dirs.len() >= MAX_CUSTOM_PORTABLE_DIRS {
            return Err(format!(
                "Limite atteinte ({MAX_CUSTOM_PORTABLE_DIRS} dossiers personnalisés maximum)."
            ));
        }

        let normalized =
            normalize_path(raw_path).ok_or_else(|| "Le chemin renseigné est vide.".to_string())?;

        if !is_safe_scannable_dir(&normalized) {
            return Err(
                "Ce dossier système ou générique ne peut pas être ajouté (sécurité Mokuro)."
                    .to_string(),
            );
        }

        let path = Path::new(&normalized);
        let meta = fs::symlink_metadata(path)
            .map_err(|_| "Ce dossier est introuvable ou inaccessible.".to_string())?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(
                "Le chemin doit pointer vers un dossier réel (hors lien symbolique).".to_string(),
            );
        }

        let lower = normalized.to_ascii_lowercase();
        if self
            .custom_portable_dirs
            .iter()
            .any(|existing| existing.to_ascii_lowercase() == lower)
        {
            return Err("Ce dossier est déjà configuré.".to_string());
        }

        self.custom_portable_dirs.push(normalized);
        Ok(())
    }

    /// Supprime un dossier personnalisé configuré (insensible à la casse).
    pub fn remove_portable_dir(&mut self, raw_path: &str) -> bool {
        let Some(normalized) = normalize_path(raw_path) else {
            return false;
        };
        let lower = normalized.to_ascii_lowercase();
        let before = self.custom_portable_dirs.len();
        self.custom_portable_dirs
            .retain(|existing| existing.to_ascii_lowercase() != lower);
        self.custom_portable_dirs.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "normalize_path suppose des chemins Windows (MOK-44)"
    )]
    fn validates_persists_and_removes_portable_dirs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("mokuro_settings_test_{nanos}"));
        let portable_dir = base.join("Tools");
        fs::create_dir_all(&portable_dir).unwrap();
        let config_file = base.join("settings.json");

        let mut settings = MokuroSettings::default();
        assert!(settings.add_portable_dir("C:\\Windows").is_err());
        assert!(settings.add_portable_dir("C:\\Program Files").is_err());
        assert!(settings.add_portable_dir("Z:\\NonExistentDir").is_err());

        settings
            .add_portable_dir(portable_dir.to_str().unwrap())
            .expect("valid dir accepted");
        assert!(
            settings
                .add_portable_dir(portable_dir.to_str().unwrap())
                .is_err()
        );

        settings.save_to_path(&config_file).unwrap();
        let mut reloaded = MokuroSettings::load_from_path(&config_file);
        assert_eq!(reloaded.custom_portable_dirs.len(), 1);
        assert!(reloaded.remove_portable_dir(portable_dir.to_str().unwrap()));
        assert!(reloaded.custom_portable_dirs.is_empty());

        let _ = fs::remove_dir_all(&base);
    }
}
