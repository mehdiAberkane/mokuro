//! Surveillance des seuils d'espace disque libre et notifications système (MOK-122).
//!
//! - Ne déclenche une notification système qu'une seule fois par franchissement de seuil
//!   (tant que le volume ne repasse pas au-dessus du seuil).
//! - Ne déclenche jamais sur un volume absent ou de capacité nulle (et `collect_local_drive_volumes`
//!   exclut déjà les volumes amovibles).

use std::collections::HashSet;
use std::sync::Mutex;

use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

use crate::models::DriveVolumeInfo;
use crate::settings::{DiskAlertRule, DiskAlertsConfig, DiskThresholdUnit};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskAlertCrossing {
    pub drive: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub rule: DiskAlertRule,
}

/// Mémorise les volumes actuellement sous leur seuil et déjà notifiés afin de n'émettre
/// qu'une seule notification système par franchissement.
#[derive(Default)]
pub struct DiskAlertState {
    notified: Mutex<HashSet<String>>,
}

impl DiskAlertState {
    pub fn evaluate_crossings(
        &self,
        drives: &[DriveVolumeInfo],
        config: &DiskAlertsConfig,
    ) -> Vec<DiskAlertCrossing> {
        let Ok(mut guard) = self.notified.lock() else {
            return Vec::new();
        };

        if !config.enabled {
            guard.clear();
            return Vec::new();
        }

        let mut present_keys = HashSet::new();
        let mut crossings = Vec::new();

        for vol in drives {
            if vol.total_bytes == 0 {
                continue;
            }
            let key = DiskAlertsConfig::normalize_volume_key(&vol.drive);
            present_keys.insert(key.clone());

            match config.effective_rule(&vol.drive) {
                Some(rule) if rule.is_below_threshold(vol.total_bytes, vol.free_bytes) => {
                    if guard.insert(key) {
                        crossings.push(DiskAlertCrossing {
                            drive: vol.drive.clone(),
                            free_bytes: vol.free_bytes,
                            total_bytes: vol.total_bytes,
                            rule: rule.clone(),
                        });
                    }
                }
                _ => {
                    guard.remove(&key);
                }
            }
        }

        // Oublier les volumes absents / débranchés : ils ne déclenchent rien.
        guard.retain(|k| present_keys.contains(k));
        crossings
    }
}

fn format_gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 10.0 {
        format!("{gb:.0} Go")
    } else {
        format!("{gb:.1} Go")
    }
}

fn format_rule(rule: &DiskAlertRule) -> String {
    match rule.unit {
        DiskThresholdUnit::Percent => format!("{} %", rule.value),
        DiskThresholdUnit::Gb => format!("{} Go", rule.value),
    }
}

/// Évalue les volumes fixes présents contre `config` et envoie une notification système
/// pour chaque nouveau franchissement.
pub fn check_and_notify(
    app: &AppHandle,
    state: &DiskAlertState,
    drives: &[DriveVolumeInfo],
    config: &DiskAlertsConfig,
) {
    let crossings = state.evaluate_crossings(drives, config);
    for alert in crossings {
        let title = format!("Espace disque faible sur {}", alert.drive);
        let body = format!(
            "Il reste {} libres sur {} (seuil : {}). Ouvrez Mokuro pour libérer de l'espace.",
            format_gb(alert.free_bytes),
            format_gb(alert.total_bytes),
            format_rule(&alert.rule),
        );
        let _ = app.notification().builder().title(title).body(body).show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(drive: &str, total_gb: u64, free_gb: u64) -> DriveVolumeInfo {
        let gb = 1024 * 1024 * 1024;
        let total = total_gb * gb;
        let free = free_gb * gb;
        DriveVolumeInfo {
            drive: drive.to_string(),
            total_bytes: total,
            free_bytes: free,
            used_bytes: total.saturating_sub(free),
        }
    }

    #[test]
    fn notifies_once_per_threshold_crossing_and_resets_when_recovered() {
        let state = DiskAlertState::default();
        let config = DiskAlertsConfig::default(); // 10 % libre par défaut

        // Au-dessus du seuil : 20 Go libres sur 100 Go (20 %) -> aucune alerte.
        assert!(
            state
                .evaluate_crossings(&[vol("C:", 100, 20)], &config)
                .is_empty()
        );

        // Franchissement : 5 Go libres sur 100 Go (5 % < 10 %) -> 1 alerte.
        let first = state.evaluate_crossings(&[vol("C:", 100, 5)], &config);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].drive, "C:");

        // Toujours sous le seuil : 4 Go libres -> pas de seconde notification.
        assert!(
            state
                .evaluate_crossings(&[vol("C:", 100, 4)], &config)
                .is_empty()
        );

        // Retour au-dessus du seuil (15 %), puis nouveau franchissement (8 %) -> nouvelle alerte.
        assert!(
            state
                .evaluate_crossings(&[vol("C:", 100, 15)], &config)
                .is_empty()
        );
        let second = state.evaluate_crossings(&[vol("C:", 100, 8)], &config);
        assert_eq!(second.len(), 1);
    }

    #[test]
    fn supports_per_volume_gb_rule_muted_volume_and_ignores_absent_or_zero_drives() {
        let state = DiskAlertState::default();
        let mut config = DiskAlertsConfig::default();
        config.per_volume.insert(
            "D:".to_string(),
            DiskAlertRule {
                enabled: true,
                unit: DiskThresholdUnit::Gb,
                value: 50,
            },
        );
        config.per_volume.insert(
            "C:".to_string(),
            DiskAlertRule {
                enabled: false,
                unit: DiskThresholdUnit::Percent,
                value: 10,
            },
        );

        // C: est coupé, D: est sous 50 Go (40 Go sur 1000 Go = 4 % mais règle Go), E: a total=0 -> seul D: déclenche.
        let crossings = state.evaluate_crossings(
            &[vol("C:", 100, 2), vol("D:", 1000, 40), vol("E:", 0, 0)],
            &config,
        );
        assert_eq!(crossings.len(), 1);
        assert_eq!(crossings[0].drive, "D:");

        // Si D: disparaît, aucune alerte.
        assert!(
            state
                .evaluate_crossings(&[vol("C:", 100, 2)], &config)
                .is_empty()
        );
    }
}
