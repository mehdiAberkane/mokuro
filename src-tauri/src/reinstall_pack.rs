//! Découverte des identifiants `winget` installés pour le « Pack de Réinstallation PC »
//! et le comparateur inter-machines (« PC Diff ») (MOK-21 / Idée F-04).
//!
//! Garanties de sécurité & vie privée :
//! - zéro appel shell (`cmd`/`powershell`), exécution directe de `winget.exe export`
//!   avec `CREATE_NO_WINDOW` et `current_dir = C:\Windows\System32` ;
//! - écriture dans un fichier temporaire unique supprimé automatiquement dès la lecture (RAII) ;
//! - aucun chemin disque personnel renvoyé au frontend : uniquement des identifiants `winget`
//!   validés par `is_valid_winget_id`, le nom de source (`winget`/`msstore`) et l'`item_id` Mokuro associé.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::InstalledItem;
use crate::package_manager::PackageManagerKind;
use crate::security_updates::{is_valid_winget_id, normalize_package_key};

#[cfg(windows)]
use crate::security_updates::resolve_winget_binary;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPackage {
    pub package_identifier: String,
    pub source: String,
    pub matched_item_id: Option<String>,
}

/// Une ligne de `Brewfile` : `brew`, `cask` ou `mas` (avec son identifiant App Store).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrewfileEntry {
    pub kind: &'static str,
    pub name: String,
    pub mas_id: Option<u64>,
}

/// Cask qui installe une application présente mais non gérée par Homebrew. Seulement proposé.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CaskSuggestion {
    pub token: String,
    pub homepage: Option<String>,
}

/// Contenu du `Brewfile`, par identifiant d'élément de l'inventaire.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BrewfileHints {
    pub entries: HashMap<String, BrewfileEntry>,
    pub suggestions: HashMap<String, CaskSuggestion>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackageDiscoveryReport {
    /// Gestionnaire de paquets qui a produit ce rapport.
    pub manager: PackageManagerKind,
    pub manager_available: bool,
    pub packages: Vec<DiscoveredPackage>,
    pub matched_by_item_id: HashMap<String, String>,
    /// De quoi écrire un `Brewfile` (macOS uniquement, MOK-57).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brewfile: Option<BrewfileHints>,
    pub checked_at_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawWingetExport {
    #[serde(rename = "Sources", default)]
    sources: Vec<RawWingetSource>,
}

#[derive(Debug, Deserialize)]
struct RawWingetSource {
    #[serde(rename = "SourceDetails")]
    source_details: Option<RawWingetSourceDetails>,
    #[serde(rename = "Packages", default)]
    packages: Vec<RawWingetPackage>,
}

#[derive(Debug, Deserialize)]
struct RawWingetSourceDetails {
    #[serde(rename = "Name")]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawWingetPackage {
    #[serde(rename = "PackageIdentifier")]
    package_identifier: Option<String>,
}

/// Parse un manifeste JSON produit par `winget export` et associe chaque `PackageIdentifier`
/// aux éléments de l'inventaire Mokuro (sans exposer aucun chemin personnel).
pub fn parse_winget_export_json(
    raw_json: &str,
    installed_items: &[InstalledItem],
) -> Result<(Vec<DiscoveredPackage>, HashMap<String, String>), String> {
    let cleaned = raw_json.trim_start_matches('\u{FEFF}').trim();
    if cleaned.is_empty() {
        return Ok((Vec::new(), HashMap::new()));
    }

    let parsed: RawWingetExport = serde_json::from_str(cleaned)
        .map_err(|err| format!("Manifeste winget export invalide : {err}"))?;

    // Indexation des éléments Mokuro pour un croisement rapide et tolérant
    let mut exact_map: HashMap<String, String> = HashMap::new();
    let mut item_keys: Vec<(String, String)> = Vec::new();
    for item in installed_items {
        let name_key = normalize_package_key(&item.name);
        if name_key.len() >= 3 {
            exact_map
                .entry(name_key.clone())
                .or_insert_with(|| item.id.clone());
            item_keys.push((name_key, item.id.clone()));
        }
        if let Some(dir_name) = item
            .install_location
            .as_deref()
            .and_then(|loc| Path::new(loc).file_name())
            .and_then(|n| n.to_str())
        {
            let dir_key = normalize_package_key(dir_name);
            if dir_key.len() >= 3 {
                exact_map.entry(dir_key).or_insert_with(|| item.id.clone());
            }
        }
    }

    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut packages: Vec<DiscoveredPackage> = Vec::new();
    let mut matched_by_item_id: HashMap<String, String> = HashMap::new();

    for source_block in parsed.sources {
        let source_name = source_block
            .source_details
            .and_then(|d| d.name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "winget".to_string());

        for pkg in source_block.packages {
            let Some(pkg_id) = pkg
                .package_identifier
                .map(|s| s.trim().to_string())
                .filter(|s| is_valid_winget_id(s))
            else {
                continue;
            };

            let dedup_key = pkg_id.to_ascii_lowercase();
            if !seen_ids.insert(dedup_key) {
                continue;
            }

            let full_key = normalize_package_key(&pkg_id.replace('.', " "));
            let tail_key = pkg_id
                .rsplit('.')
                .next()
                .map(normalize_package_key)
                .unwrap_or_default();

            let matched_item_id = exact_map
                .get(&tail_key)
                .or_else(|| exact_map.get(&full_key))
                .cloned()
                .or_else(|| {
                    item_keys
                        .iter()
                        .find(|(ik, _)| {
                            (tail_key.len() >= 4
                                && (ik.starts_with(&tail_key) || tail_key.starts_with(ik.as_str())))
                                || (full_key.len() >= 5
                                    && (ik.starts_with(&full_key)
                                        || full_key.starts_with(ik.as_str())))
                        })
                        .map(|(_, id)| id.clone())
                });

            if let Some(ref item_id) = matched_item_id {
                matched_by_item_id
                    .entry(item_id.clone())
                    .or_insert_with(|| pkg_id.clone());
            }

            packages.push(DiscoveredPackage {
                package_identifier: pkg_id,
                source: source_name.clone(),
                matched_item_id,
            });
        }
    }

    packages.sort_by_key(|p| p.package_identifier.to_ascii_lowercase());
    Ok((packages, matched_by_item_id))
}

#[cfg(windows)]
struct TempDirGuard(std::path::PathBuf);

#[cfg(windows)]
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
fn create_exclusive_temp_dir(checked_at_ms: u64) -> Result<std::path::PathBuf, String> {
    let base = std::env::temp_dir();
    let pid = std::process::id();
    for attempt in 0..32u32 {
        let candidate = base.join(format!(
            "mokuro-winget-export-{pid}-{checked_at_ms}-{attempt}"
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "Impossible de créer le dossier temporaire d'export winget : {err}"
                ));
            }
        }
    }
    Err("Impossible de créer un dossier temporaire unique pour winget export.".to_string())
}

/// Exécute `winget export` en lecture seule (sans shell, sans fenêtre console) vers un fichier
/// temporaire dans un dossier exclusif nettoyé immédiatement après lecture (MOK-34).
#[cfg(windows)]
pub fn run_winget_export_discovery(installed_items: &[InstalledItem]) -> PackageDiscoveryReport {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use crate::security_updates::{TimedCommandOutcome, run_command_with_timeout};

    let checked_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);

    let Some(winget_bin) = resolve_winget_binary() else {
        return PackageDiscoveryReport {
            manager: PackageManagerKind::Winget,
            manager_available: false,
            packages: Vec::new(),
            matched_by_item_id: HashMap::new(),
            brewfile: None,
            checked_at_ms,
            error: Some(
                "winget introuvable dans %LOCALAPPDATA%\\Microsoft\\WindowsApps.".to_string(),
            ),
        };
    };

    let temp_dir = match create_exclusive_temp_dir(checked_at_ms) {
        Ok(dir) => dir,
        Err(err) => {
            return PackageDiscoveryReport {
                manager: PackageManagerKind::Winget,
                manager_available: true,
                packages: Vec::new(),
                matched_by_item_id: HashMap::new(),
                brewfile: None,
                checked_at_ms,
                error: Some(err),
            };
        }
    };
    let _cleanup = TempDirGuard(temp_dir.clone());
    let temp_path = temp_dir.join("export.json");

    let mut cmd = Command::new(&winget_bin);
    cmd.args([
        "export",
        "-o",
        &temp_path.to_string_lossy(),
        "--accept-source-agreements",
        "--disable-interactivity",
    ])
    .current_dir(crate::actions::system_dir())
    .creation_flags(CREATE_NO_WINDOW);

    let cancel = AtomicBool::new(false);
    match run_command_with_timeout(&mut cmd, Duration::from_secs(90), &cancel) {
        Ok(TimedCommandOutcome::Finished { stderr, .. }) => {
            if !temp_path.is_file() {
                let stderr = stderr.trim().to_string();
                let detail = if stderr.is_empty() {
                    "winget export n'a généré aucun manifeste exploitable.".to_string()
                } else {
                    stderr
                };
                return PackageDiscoveryReport {
                    manager: PackageManagerKind::Winget,
                    manager_available: true,
                    packages: Vec::new(),
                    matched_by_item_id: HashMap::new(),
                    brewfile: None,
                    checked_at_ms,
                    error: Some(detail),
                };
            }

            match std::fs::read_to_string(&temp_path) {
                Ok(content) => match parse_winget_export_json(&content, installed_items) {
                    Ok((packages, matched_by_item_id)) => PackageDiscoveryReport {
                        manager: PackageManagerKind::Winget,
                        manager_available: true,
                        packages,
                        matched_by_item_id,
                        brewfile: None,
                        checked_at_ms,
                        error: None,
                    },
                    Err(err) => PackageDiscoveryReport {
                        manager: PackageManagerKind::Winget,
                        manager_available: true,
                        packages: Vec::new(),
                        matched_by_item_id: HashMap::new(),
                        brewfile: None,
                        checked_at_ms,
                        error: Some(err),
                    },
                },
                Err(err) => PackageDiscoveryReport {
                    manager: PackageManagerKind::Winget,
                    manager_available: true,
                    packages: Vec::new(),
                    matched_by_item_id: HashMap::new(),
                    brewfile: None,
                    checked_at_ms,
                    error: Some(format!(
                        "Impossible de lire le manifeste temporaire : {err}"
                    )),
                },
            }
        }
        Ok(TimedCommandOutcome::TimedOut) => PackageDiscoveryReport {
            manager: PackageManagerKind::Winget,
            manager_available: true,
            packages: Vec::new(),
            matched_by_item_id: HashMap::new(),
            brewfile: None,
            checked_at_ms,
            error: Some(
                "winget export a dépassé le délai maximal (90 s) et a été interrompu.".to_string(),
            ),
        },
        Ok(TimedCommandOutcome::Cancelled) => PackageDiscoveryReport {
            manager: PackageManagerKind::Winget,
            manager_available: true,
            packages: Vec::new(),
            matched_by_item_id: HashMap::new(),
            brewfile: None,
            checked_at_ms,
            error: Some("Export winget annulé.".to_string()),
        },
        Err(err) => PackageDiscoveryReport {
            manager: PackageManagerKind::Winget,
            manager_available: false,
            packages: Vec::new(),
            matched_by_item_id: HashMap::new(),
            brewfile: None,
            checked_at_ms,
            error: Some(format!(
                "winget introuvable ou inaccessible sur cette machine ({err})."
            )),
        },
    }
}

#[cfg(not(windows))]
pub fn run_winget_export_discovery(_installed_items: &[InstalledItem]) -> PackageDiscoveryReport {
    let checked_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    PackageDiscoveryReport {
        manager: PackageManagerKind::Winget,
        manager_available: false,
        packages: Vec::new(),
        matched_by_item_id: HashMap::new(),
        brewfile: None,
        checked_at_ms,
        error: Some("winget est uniquement disponible sous Windows.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource, StartupImpact};

    fn sample_item(id: &str, name: &str, location: Option<&str>) -> InstalledItem {
        InstalledItem {
            id: id.to_string(),
            name: name.to_string(),
            kind: ItemKind::Program,
            source: ItemSource::RegistryHklm64,
            publisher: None,
            version: Some("1.0.0".to_string()),
            install_location: location.map(str::to_string),
            drive: Some("C:".to_string()),
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            version_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: StartupImpact::None,
            startup_entries: Vec::new(),
        }
    }

    #[test]
    fn parses_winget_export_json_deduplicates_filters_invalid_and_matches_inventory() {
        let raw = "\u{FEFF}{
            \"$schema\": \"https://aka.ms/winget-packages.schema.2.0.json\",
            \"Sources\": [
                {
                    \"SourceDetails\": { \"Name\": \"winget\" },
                    \"Packages\": [
                        { \"PackageIdentifier\": \"7zip.7zip\" },
                        { \"PackageIdentifier\": \"Microsoft.VisualStudioCode\" },
                        { \"PackageIdentifier\": \"7zip.7zip\" },
                        { \"PackageIdentifier\": \"bad; calc.exe\" }
                    ]
                },
                {
                    \"SourceDetails\": { \"Name\": \"msstore\" },
                    \"Packages\": [
                        { \"PackageIdentifier\": \"9NBLGGH4NNS1\" }
                    ]
                }
            ]
        }";

        let items = vec![
            sample_item(
                "reg:hklm64:7-Zip",
                "7-Zip 24.09 (x64 edition)",
                Some("C:\\Program Files\\7-Zip"),
            ),
            sample_item(
                "reg:hkcu:VSCode",
                "Microsoft Visual Studio Code (User)",
                Some("C:\\Users\\Demo\\AppData\\Local\\Programs\\Microsoft VS Code"),
            ),
        ];

        let (packages, matched) =
            parse_winget_export_json(raw, &items).expect("le JSON winget doit être valide");

        assert_eq!(packages.len(), 3);
        assert_eq!(
            matched.get("reg:hklm64:7-Zip").map(String::as_str),
            Some("7zip.7zip")
        );
        assert_eq!(
            matched.get("reg:hkcu:VSCode").map(String::as_str),
            Some("Microsoft.VisualStudioCode")
        );
        assert!(
            packages
                .iter()
                .any(|p| p.package_identifier == "9NBLGGH4NNS1" && p.source == "msstore")
        );
        assert!(
            !packages
                .iter()
                .any(|p| p.package_identifier.contains("calc"))
        );
    }
}
