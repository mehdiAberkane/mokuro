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
    /// Application d'un dossier `Applications` de macOS (`/Applications`, `~/Applications`).
    MacApp,
    /// Application installée par le Mac App Store (reçu `_MASReceipt`).
    MacAppStore,
    HomebrewCask,
    HomebrewFormula,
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
    /// Lancé à la demande ou à heure fixe, pas à l'ouverture de session (macOS).
    #[serde(default)]
    pub on_demand: bool,
    /// Commun à plusieurs applications du même éditeur (macOS).
    #[serde(default)]
    pub shared: bool,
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
    /// Âge de la version en place, quand il diffère de la date d'installation (macOS).
    #[serde(default)]
    pub version_date: Option<String>,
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

/// Capacité et espace libre réels d'un volume local : `drive` est une lettre (`"C:"`) sous
/// Windows, un point de montage (`"/"`, `"/Volumes/…"`) sous macOS.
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

/// Décode les entités XML courantes (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#...;`, `&#x...;`)
/// pour tous les lecteurs XML (manifestes AppX, Xbox, Chocolatey, tâches planifiées) (MOK-36).
pub fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        let Some(semi_idx) = after_amp.find(';') else {
            out.push_str(&rest[amp_idx..]);
            return out;
        };
        let entity = &after_amp[..semi_idx];
        let decoded: Option<char> = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after_amp[semi_idx + 1..];
        } else {
            out.push('&');
            rest = after_amp;
        }
    }
    out.push_str(rest);
    out
}

/// Compare deux chaînes de version champ par champ en nombres (ex. `10.2` > `9.8`) (MOK-36).
pub fn compare_version_numbers(a: Option<&str>, b: Option<&str>) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    match (a, b) {
        (None, None) => Ordering::Equal,
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (Some(va), Some(vb)) => {
            let mut pa = va.trim().trim_start_matches(['v', 'V']).split('.');
            let mut pb = vb.trim().trim_start_matches(['v', 'V']).split('.');
            loop {
                match (pa.next(), pb.next()) {
                    (None, None) => return Ordering::Equal,
                    (sa, sb) => {
                        let na = sa
                            .and_then(|s| s.split('-').next())
                            .and_then(|s| s.parse::<u64>().ok());
                        let nb = sb
                            .and_then(|s| s.split('-').next())
                            .and_then(|s| s.parse::<u64>().ok());
                        let ord = match (na, nb) {
                            (Some(x), Some(y)) => x.cmp(&y),
                            (Some(x), None) => x.cmp(&0),
                            (None, Some(y)) => 0.cmp(&y),
                            (None, None) => sa.unwrap_or("").cmp(sb.unwrap_or("")),
                        };
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                }
            }
        }
    }
}

/// Normalise une chaîne optionnelle (trim, vide -> None).
pub fn clean_opt_string(raw: Option<&str>) -> Option<String> {
    raw.map(|s| s.trim().trim_matches('\0').trim())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Normalise un chemin Windows : supprime les guillemets, espaces superflus et séparateurs finaux
/// (tout en conservant la racine de lecteur telle que `C:\`).
/// Normalise un chemin : séparateurs Windows (`\\`) pour un chemin Windows, chemin POSIX
/// laissé tel quel (hors `/` final) hors de Windows. Sous Windows, le comportement est inchangé.
pub fn normalize_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return None;
    }
    #[cfg(not(windows))]
    if is_posix_path(trimmed) {
        return normalize_posix_path(trimmed);
    }
    normalize_windows_path(trimmed)
}

/// Chemin POSIX absolu (`/…`) ou relatif au dossier personnel (`~`, `~/…`).
pub fn is_posix_path(path: &str) -> bool {
    path.starts_with('/') || path == "~" || path.starts_with("~/")
}

#[cfg_attr(windows, allow(dead_code))]
fn normalize_posix_path(trimmed: &str) -> Option<String> {
    let cleaned = trimmed.trim_end_matches('/');
    if cleaned.is_empty() {
        // `/` (ou `///`) : la racine reste la racine.
        return Some("/".to_string());
    }
    Some(cleaned.to_string())
}

fn normalize_windows_path(trimmed: &str) -> Option<String> {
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

/// Volume d'un chemin : lettre de lecteur en majuscule (ex. `"C:"`) pour un chemin Windows ;
/// hors de Windows, point de montage d'un chemin POSIX (`/Volumes/<nom>`, sinon `/`).
pub fn extract_drive(path: &str) -> Option<String> {
    let trimmed = path.trim().trim_matches('"');
    #[cfg(not(windows))]
    if trimmed.starts_with('/') {
        return Some(posix_volume_of(trimmed));
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Point de montage d'un chemin POSIX absolu : `/Volumes/<nom>` pour un volume monté, sinon
/// le volume de démarrage `/`.
pub fn posix_volume_of(path: &str) -> String {
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    match (parts.next(), parts.next()) {
        (Some("Volumes"), Some(name)) => format!("/Volumes/{name}"),
        _ => "/".to_string(),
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

    // Déjà au format ISO YYYY-MM-DD (découpe sûre vis-à-vis des caractères multi-octets, MOK-29)
    if let Some(candidate) = s.get(0..10) {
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
    #[cfg(not(windows))]
    fn keeps_macos_paths_and_finds_their_volume() {
        assert_eq!(
            normalize_path("/Applications/Foo Bar.app"),
            Some("/Applications/Foo Bar.app".to_string())
        );
        assert_eq!(
            normalize_path("  \"/Users/alice/Applications/\" "),
            Some("/Users/alice/Applications".to_string())
        );
        assert_eq!(normalize_path("/"), Some("/".to_string()));
        assert_eq!(normalize_path("~/Library"), Some("~/Library".to_string()));
        // Un chemin Windows (pack importé, données de test) reste normalisé à la Windows.
        assert_eq!(
            normalize_path("C:/Games/Steam/"),
            Some("C:\\Games\\Steam".to_string())
        );
        assert_eq!(
            extract_drive("/Applications/Foo.app"),
            Some("/".to_string())
        );
        assert_eq!(
            extract_drive("/Volumes/Data/Games/Foo.app"),
            Some("/Volumes/Data".to_string())
        );
        assert_eq!(extract_drive("C:\\Games"), Some("C:".to_string()));
    }

    #[test]
    fn posix_volumes_are_mount_points() {
        assert_eq!(posix_volume_of("/"), "/");
        assert_eq!(posix_volume_of("/Volumes"), "/");
        assert_eq!(posix_volume_of("/Volumes/Backup 2/x"), "/Volumes/Backup 2");
        assert!(is_posix_path("/Applications") && is_posix_path("~") && !is_posix_path("C:\\x"));
    }

    #[test]
    fn item_sources_serialize_in_snake_case_and_read_old_caches() {
        for (source, text) in [
            (ItemSource::MacApp, "mac_app"),
            (ItemSource::MacAppStore, "mac_app_store"),
            (ItemSource::HomebrewCask, "homebrew_cask"),
            (ItemSource::HomebrewFormula, "homebrew_formula"),
            (ItemSource::RegistryHklm64, "registry_hklm_64"),
            (ItemSource::MsStore, "ms_store"),
        ] {
            let json = serde_json::to_string(&source).unwrap();
            assert_eq!(json, format!("\"{text}\""));
            assert_eq!(serde_json::from_str::<ItemSource>(&json).unwrap(), source);
        }
        // Anciennes valeurs encore lues (cache d'inventaire écrit par une version précédente).
        assert_eq!(
            serde_json::from_str::<ItemSource>("\"registry_hklm64\"").unwrap(),
            ItemSource::RegistryHklm64
        );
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
        // Caractères multi-octets CJK à cheval sur l'octet 10 : ne doit jamais paniquer (MOK-29)
        assert_eq!(normalize_install_date("2024年01月15日"), None);
        assert_eq!(normalize_install_date("日本語テスト文字列"), None);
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

    #[test]
    fn decodes_xml_entities_and_compares_versions_numerically() {
        assert_eq!(
            decode_xml_entities("Tom &amp; Jerry &#x2014; &quot;v1&quot; &#39;ok&#39;"),
            "Tom & Jerry — \"v1\" 'ok'"
        );
        assert_eq!(
            compare_version_numbers(Some("10.2.0.0"), Some("9.8.0.0")),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_version_numbers(Some("1.10"), Some("1.2")),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_version_numbers(Some("2.0.0"), Some("2.0")),
            std::cmp::Ordering::Equal
        );
    }
}
