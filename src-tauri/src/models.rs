use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Program,
    Game,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ItemSource {
    #[serde(rename = "registry_hklm_64", alias = "registry_hklm64")]
    RegistryHklm64,
    #[serde(rename = "registry_hklm_32", alias = "registry_hklm32")]
    RegistryHklm32,
    RegistryHkcu,
    Steam,
    Launcher,
    Scoop,
    Chocolatey,
    Cargo,
    Portable,
    MsStore,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SizeSource {
    DiskExact,
    /// Mesure disque interrompue (délai, plafond d'entrées ou de profondeur) :
    /// la taille est un minimum (« au moins X »), jamais présentée comme exacte.
    DiskPartial,
    SteamManifest,
    RegistryEstimated,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartupImpact {
    #[default]
    None,
    Active,
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartupEntry {
    pub name: String,
    pub source: String,
    pub command: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstalledItem {
    pub id: String,
    pub name: String,
    pub kind: ItemKind,
    pub source: ItemSource,
    pub publisher: Option<String>,
    pub version: Option<String>,
    pub install_location: Option<String>,
    pub drive: Option<String>,
    pub size_bytes: Option<u64>,
    pub size_source: SizeSource,
    pub install_date: Option<String>,
    pub last_used_at: Option<String>,
    pub uninstall_string: Option<String>,
    pub display_icon: Option<String>,
    #[serde(default)]
    pub icon_cache_path: Option<String>,
    pub steam_app_id: Option<u32>,
    #[serde(default)]
    pub startup_impact: StartupImpact,
    #[serde(default)]
    pub startup_entries: Vec<StartupEntry>,
}

/// Capacité et espace libre réels d'un volume local Windows (via `GetDiskFreeSpaceExW`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DriveVolumeInfo {
    pub drive: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InventorySnapshot {
    pub items: Vec<InstalledItem>,
    #[serde(default)]
    pub drives: Vec<DriveVolumeInfo>,
    pub scanned_at_ms: u64,
    pub scan_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ItemSizeUpdate {
    pub id: String,
    pub size_bytes: u64,
    pub size_source: SizeSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SizeUpdateBatch {
    /// Scan à l'origine du lot : l'interface ignore ceux d'un scan remplacé.
    pub scan_id: u64,
    pub updates: Vec<ItemSizeUpdate>,
    pub completed: usize,
    pub total: usize,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ItemIconUpdate {
    pub id: String,
    pub icon_cache_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IconUpdateBatch {
    /// Scan à l'origine du lot : l'interface ignore ceux d'un scan remplacé.
    pub scan_id: u64,
    pub updates: Vec<ItemIconUpdate>,
    pub completed: usize,
    pub total: usize,
    pub done: bool,
}

/// Événement émis côté Rust lorsqu'un désinstalleur suivi se termine (ou que le programme disparaît).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UninstallFinishedEvent {
    pub item_id: String,
    pub item_name: String,
    pub exit_code: Option<i32>,
}

/// Normalise une chaîne optionnelle (trim, vide -> None).
pub fn clean_opt_string(raw: Option<&str>) -> Option<String> {
    raw.map(|s| s.trim().trim_matches('\0').trim())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Normalise un chemin Windows : supprime les guillemets, espaces superflus et séparateurs finaux
/// (tout en conservant la racine de lecteur telle que `C:\`).
pub fn normalize_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }

    let replaced = trimmed.replace('/', "\\");
    let bytes = replaced.as_bytes();
    if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return Some(replaced);
    }

    let cleaned = replaced.trim_end_matches('\\');
    if cleaned.is_empty() {
        None
    } else if cleaned.len() == 2
        && cleaned.as_bytes()[0].is_ascii_alphabetic()
        && cleaned.as_bytes()[1] == b':'
    {
        Some(format!("{cleaned}\\"))
    } else {
        Some(cleaned.to_string())
    }
}

/// Extrait la lettre de lecteur en majuscule (ex. `"C:"`) depuis un chemin Windows.
pub fn extract_drive(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_matches('"');
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Normalise les formats de date couramment rencontrés dans le Registre Windows vers `YYYY-MM-DD`.
pub fn normalize_install_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }

    // Format standard MSI / Registre : YYYYMMDD
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        let year: u16 = s[0..4].parse().ok()?;
        let month: u8 = s[4..6].parse().ok()?;
        let day: u8 = s[6..8].parse().ok()?;
        if (1990..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day) {
            return Some(format!("{year:04}-{month:02}-{day:02}"));
        }
        return None;
    }

    // Déjà au format ISO YYYY-MM-DD
    if s.len() >= 10 {
        let candidate = &s[0..10];
        let parts: Vec<&str> = candidate.split('-').collect();
        if parts.len() == 3
            && parts[0].len() == 4
            && parts[1].len() == 2
            && parts[2].len() == 2
            && let (Ok(y), Ok(m), Ok(d)) = (
                parts[0].parse::<u16>(),
                parts[1].parse::<u8>(),
                parts[2].parse::<u8>(),
            )
            && (1990..=2100).contains(&y)
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
        {
            return Some(format!("{y:04}-{m:02}-{d:02}"));
        }
    }

    None
}

/// Vérifie qu'un dossier candidat n'est pas un dossier système générique Windows.
fn is_generic_system_dir(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let trimmed = lower.trim_end_matches('\\');
    matches!(
        trimmed,
        "c:" | "d:"
            | "e:"
            | "c:\\windows"
            | "c:\\windows\\system32"
            | "c:\\windows\\syswow64"
            | "c:\\windows\\installer"
            | "c:\\program files"
            | "c:\\program files (x86)"
            | "c:\\programdata"
    ) || trimmed.starts_with("c:\\windows\\installer\\")
}

/// Tente d'extraire un dossier d'installation plausible à partir d'une valeur `DisplayIcon`
/// (ex: `"C:\Program Files\App\app.exe",0`).
pub fn infer_dir_from_icon_or_cmd(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Ignore les commandes msiexec / rundll32 / protocoles URI
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("msiexec")
        || lower.starts_with("rundll32")
        || lower.contains("://")
        || lower.starts_with("cmd")
    {
        return None;
    }

    // Extrait le chemin avant le `,index` ou les arguments
    let candidate = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        let before_comma = trimmed.split(',').next().unwrap_or(trimmed);
        // Cherche la fin d'un exécutable ou d'une icône connue si des arguments suivent
        if let Some(pos) = find_executable_end(before_comma) {
            &before_comma[..pos]
        } else {
            before_comma
        }
    };

    let normalized = normalize_path(candidate)?;
    // Doit ressembler à un chemin absolu avec lettre de lecteur
    extract_drive(&normalized)?;

    let parent = Path::new(&normalized).parent()?.to_str()?;
    let parent_norm = normalize_path(parent)?;
    if is_generic_system_dir(&parent_norm) {
        None
    } else {
        Some(parent_norm)
    }
}

fn find_executable_end(s: &str) -> Option<usize> {
    let lower = s.to_ascii_lowercase();
    for ext in [".exe", ".ico", ".dll", ".bat", ".cmd"] {
        if let Some(idx) = lower.find(ext) {
            return Some(idx + ext.len());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_windows_paths_and_extracts_drive() {
        assert_eq!(
            normalize_path("  \"C:/Program Files/Mokuro/\"  "),
            Some("C:\\Program Files\\Mokuro".to_string())
        );
        assert_eq!(normalize_path("D:\\"), Some("D:\\".to_string()));
        assert_eq!(extract_drive("d:\\Games\\Steam"), Some("D:".to_string()));
        assert_eq!(extract_drive("relative\\path"), None);
    }

    #[test]
    fn normalizes_install_dates() {
        assert_eq!(
            normalize_install_date("20261128"),
            Some("2026-11-28".to_string())
        );
        assert_eq!(
            normalize_install_date("2026-05-14"),
            Some("2026-05-14".to_string())
        );
        assert_eq!(normalize_install_date("invalid"), None);
        assert_eq!(normalize_install_date("20269999"), None);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "découpe de chemins Windows par std::path")]
    fn infers_install_dir_from_display_icon_safely() {
        assert_eq!(
            infer_dir_from_icon_or_cmd("\"C:\\Program Files\\7-Zip\\7zFM.exe\",0"),
            Some("C:\\Program Files\\7-Zip".to_string())
        );
        assert_eq!(
            infer_dir_from_icon_or_cmd("C:\\Windows\\System32\\msiexec.exe /X{1234}"),
            None
        );
        assert_eq!(infer_dir_from_icon_or_cmd("MsiExec.exe /I{GUID}"), None);
        assert_eq!(
            infer_dir_from_icon_or_cmd("C:\\Windows\\Installer\\{GUID}\\icon.ico"),
            None
        );
    }
}
