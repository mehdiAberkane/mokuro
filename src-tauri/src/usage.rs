//! Détection de la dernière utilisation des programmes et jeux (MOK-7).
//!
//! Croise plusieurs signaux locaux en lecture seule (zéro shell, zéro élévation requise) :
//! - Steam `userdata/<id>/config/localconfig.vdf` (`LastPlayed` par AppID) ;
//! - Windows `UserAssist` (`HKCU\...\Explorer\UserAssist\{GUID}\Count`, décodage ROT13 + FILETIME) ;
//! - Windows `BAM` (`HKLM\SYSTEM\CurrentControlSet\Services\bam\State\UserSettings`, si lisible) ;
//! - macOS : date de dernière ouverture connue de Spotlight (`mac_bundle`, MOK-53) ;
//! - Métadonnées NTFS non intrusives (`accessed()` strictement postérieur à `modified()`,
//!   uniquement sur fichiers locaux réels filtrés par `fs_guard`).

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::fs_guard::{is_safe_scannable_dir, should_skip_entry_metadata};
use crate::icons::parse_display_icon_spec;
use crate::models::{InstalledItem, normalize_path};
use crate::scanners::steam::{detect_steam_root_paths, unix_secs_to_iso_date};

/// Différence en secondes entre l'époque FILETIME (1601-01-01) et l'époque Unix (1970-01-01).
const FILETIME_UNIX_EPOCH_DIFF_SECS: u64 = 11_644_473_600;
const HUNDRED_NANOS_PER_SEC: u64 = 10_000_000;
const MIN_VALID_UNIX_SECS: u64 = 946_684_800; // 2000-01-01
const MAX_VALID_UNIX_SECS: u64 = 4_102_444_800; // 2100-01-01

/// Signal d'exécution horodaté (chemin exécutable normalisé ou suffixe volume BAM -> timestamp Unix s).
#[derive(Debug, Clone, Default)]
pub struct UsageSignals {
    /// AppID Steam -> timestamp Unix (secondes) de dernière session (`localconfig.vdf`).
    pub steam_last_played: HashMap<u32, u64>,
    /// Chemin complet en minuscules (`c:\program files\...\app.exe`) -> timestamp Unix (secondes).
    pub exe_paths: HashMap<String, u64>,
    /// Suffixe relatif au volume en minuscules (`\program files\...\app.exe`, issu de BAM) -> timestamp Unix.
    pub volume_suffixes: HashMap<String, u64>,
}

impl UsageSignals {
    pub fn record_steam(&mut self, app_id: u32, unix_secs: u64) {
        if (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&unix_secs) {
            self.steam_last_played
                .entry(app_id)
                .and_modify(|cur| *cur = (*cur).max(unix_secs))
                .or_insert(unix_secs);
        }
    }

    pub fn record_exe_path(&mut self, path: &str, unix_secs: u64) {
        if !(MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&unix_secs) {
            return;
        }
        let Some(norm) = normalize_path(path) else {
            return;
        };
        let lower = norm.to_ascii_lowercase();
        self.exe_paths
            .entry(lower)
            .and_modify(|cur| *cur = (*cur).max(unix_secs))
            .or_insert(unix_secs);
    }

    pub fn record_volume_suffix(&mut self, suffix: &str, unix_secs: u64) {
        if !(MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&unix_secs) {
            return;
        }
        let cleaned = suffix.trim().replace('/', "\\").to_ascii_lowercase();
        if !cleaned.starts_with('\\') || cleaned.len() < 4 {
            return;
        }
        self.volume_suffixes
            .entry(cleaned)
            .and_modify(|cur| *cur = (*cur).max(unix_secs))
            .or_insert(unix_secs);
    }
}

/// Décode une chaîne ROT13 (utilisée par Windows `UserAssist`).
pub fn rot13_decode(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            'a'..='m' | 'A'..='M' => ((c as u8) + 13) as char,
            'n'..='z' | 'N'..='Z' => ((c as u8) - 13) as char,
            other => other,
        })
        .collect()
}

/// Convertit un FILETIME Windows 64-bit (100 ns depuis 1601-01-01) en timestamp Unix (secondes).
pub fn filetime_to_unix_secs(filetime: u64) -> Option<u64> {
    let secs_since_1601 = filetime / HUNDRED_NANOS_PER_SEC;
    let unix = secs_since_1601.checked_sub(FILETIME_UNIX_EPOCH_DIFF_SECS)?;
    if (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&unix) {
        Some(unix)
    } else {
        None
    }
}

/// Extrait le timestamp Unix d'une valeur binaire `UserAssist` (Windows 7/10/11 : 72 octets, FILETIME aux octets 60..68).
pub fn parse_userassist_blob(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 68 {
        return None;
    }
    let ft = u64::from_le_bytes(bytes[60..68].try_into().ok()?);
    filetime_to_unix_secs(ft)
}

/// Extrait le timestamp Unix d'une valeur binaire `BAM` (FILETIME aux octets 0..8).
pub fn parse_bam_blob(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 8 {
        return None;
    }
    let ft = u64::from_le_bytes(bytes[0..8].try_into().ok()?);
    filetime_to_unix_secs(ft)
}

/// Remplace un préfixe GUID KnownFolder Windows dans un chemin `UserAssist`
/// (ex. `{6D809377-6AF0-444B-8957-A3773F02200E}\App\app.exe` -> `C:\Program Files\App\app.exe`).
pub fn expand_known_folder_guid_with_env(
    raw: &str,
    program_files: &str,
    program_files_x86: &str,
    local_app_data: &str,
    roaming_app_data: &str,
    user_profile: &str,
    system_root: &str,
) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') {
        return normalize_path(trimmed);
    }

    let close = trimmed.find('}')?;
    let guid = trimmed[..=close].to_ascii_uppercase();
    let rest = trimmed[close + 1..].trim_start_matches(['\\', '/']);

    let base = match guid.as_str() {
        // FOLDERID_ProgramFiles / FOLDERID_ProgramFilesX64
        "{905E63B6-C1BF-494E-B29C-65B732D3D21A}" | "{6D809377-6AF0-444B-8957-A3773F02200E}" => {
            program_files
        }
        // FOLDERID_ProgramFilesX86
        "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}" => program_files_x86,
        // FOLDERID_LocalAppData
        "{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}" => local_app_data,
        // FOLDERID_RoamingAppData
        "{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}" => roaming_app_data,
        // FOLDERID_Profile / Desktop / Downloads
        "{5E6C858F-0E22-4760-9AFE-EA3317B67173}" => user_profile,
        // FOLDERID_Windows
        "{F38BF404-1D43-42F2-9305-67DE0B28FC23}" => system_root,
        _ => return None,
    };

    if base.is_empty() {
        return None;
    }

    let combined = if rest.is_empty() {
        base.to_string()
    } else {
        format!("{}\\{}", base.trim_end_matches('\\'), rest)
    };
    normalize_path(&combined)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn expand_known_folder_guid(raw: &str) -> Option<String> {
    let pf = env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".to_string());
    let pf86 =
        env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".to_string());
    let local = env::var("LOCALAPPDATA").unwrap_or_default();
    let roaming = env::var("APPDATA").unwrap_or_default();
    let profile = env::var("USERPROFILE").unwrap_or_default();
    let sysroot = env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());

    expand_known_folder_guid_with_env(raw, &pf, &pf86, &local, &roaming, &profile, &sysroot)
}

/// Convertit un chemin noyau Windows BAM (`\Device\HarddiskVolume3\Program Files\App\app.exe`)
/// en suffixe relatif au volume (`\program files\app\app.exe`).
pub fn extract_bam_volume_suffix(device_path: &str) -> Option<String> {
    let replaced = device_path.trim().replace('/', "\\");
    let lower = replaced.to_ascii_lowercase();
    let rest = lower.strip_prefix("\\device\\harddiskvolume")?;
    let slash_pos = rest.find('\\')?;
    let suffix = &rest[slash_pos..];
    if suffix.len() > 3 {
        Some(suffix.to_string())
    } else {
        None
    }
}

/// Extrait les deux premiers tokens entre guillemets sur une ligne VDF.
fn parse_vdf_tokens(line: &str) -> (Option<String>, Option<String>) {
    let mut tokens = Vec::with_capacity(2);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'/') {
            break;
        }
        if c == '"' {
            let mut buf = String::new();
            let mut escaped = false;
            for next in chars.by_ref() {
                if escaped {
                    buf.push(next);
                    escaped = false;
                } else if next == '\\' {
                    escaped = true;
                } else if next == '"' {
                    break;
                } else {
                    buf.push(next);
                }
            }
            tokens.push(buf);
            if tokens.len() == 2 {
                break;
            }
        }
    }
    match tokens.len() {
        0 => (None, None),
        1 => (Some(tokens.remove(0)), None),
        _ => {
            let v = tokens.remove(1);
            let k = tokens.remove(0);
            (Some(k), Some(v))
        }
    }
}

/// Parse un fichier Steam `localconfig.vdf` et retourne `AppID -> LastPlayed` (timestamp Unix en secondes).
pub fn parse_steam_localconfig_last_played(content: &str) -> HashMap<u32, u64> {
    let mut result: HashMap<u32, u64> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut pending_section: Option<String> = None;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed == "{" {
            let name = pending_section
                .take()
                .unwrap_or_default()
                .to_ascii_lowercase();
            stack.push(name);
            continue;
        }
        if trimmed == "}" {
            stack.pop();
            pending_section = None;
            continue;
        }

        let (k_opt, v_opt) = parse_vdf_tokens(trimmed);
        match (k_opt, v_opt) {
            (Some(key), None) => {
                pending_section = Some(key);
            }
            (Some(key), Some(val)) => {
                pending_section = None;
                if key.eq_ignore_ascii_case("lastplayed")
                    && let Ok(ts) = val.trim().parse::<u64>()
                    && (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&ts)
                    && stack.len() >= 2
                    && stack[stack.len() - 2] == "apps"
                    && let Ok(app_id) = stack[stack.len() - 1].parse::<u32>()
                {
                    result
                        .entry(app_id)
                        .and_modify(|cur| *cur = (*cur).max(ts))
                        .or_insert(ts);
                }
            }
            _ => {}
        }
    }

    result
}

/// Scanne les fichiers `<steam_root>/userdata/<user_id>/config/localconfig.vdf`.
pub fn collect_steam_localconfig_signals(steam_roots: &[PathBuf], signals: &mut UsageSignals) {
    for root in steam_roots {
        let userdata = root.join("userdata");
        let Ok(users) = fs::read_dir(&userdata) else {
            continue;
        };
        for user_entry in users.flatten() {
            let cfg_path = user_entry.path().join("config").join("localconfig.vdf");
            let Ok(meta) = fs::symlink_metadata(&cfg_path) else {
                continue;
            };
            // Garde-fou taille max (32 Mo) + pas de symlink/Cloud
            if !meta.is_file() || meta.len() > 32 * 1024 * 1024 || should_skip_entry_metadata(&meta)
            {
                continue;
            }
            let Ok(content) = fs::read_to_string(&cfg_path) else {
                continue;
            };
            for (app_id, ts) in parse_steam_localconfig_last_played(&content) {
                signals.record_steam(app_id, ts);
            }
        }
    }
}

/// Collecte les signaux Windows `UserAssist` (HKCU) et `BAM` (HKLM, si accessible).
#[cfg(windows)]
fn collect_windows_registry_usage_signals(signals: &mut UsageSignals) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    // 1. UserAssist (HKCU, aucune élévation requise)
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(ua_root) = hkcu.open_subkey_with_flags(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist",
        KEY_READ,
    ) {
        for guid_sub in ua_root.enum_keys().flatten() {
            let Ok(count_key) =
                ua_root.open_subkey_with_flags(format!("{guid_sub}\\Count"), KEY_READ)
            else {
                continue;
            };
            for (encoded_name, reg_val) in count_key.enum_values().flatten() {
                let Some(ts) = parse_userassist_blob(&reg_val.bytes) else {
                    continue;
                };
                let decoded = rot13_decode(&encoded_name);
                if !decoded.to_ascii_lowercase().ends_with(".exe") {
                    continue;
                }
                if let Some(resolved) = expand_known_folder_guid(&decoded) {
                    signals.record_exe_path(&resolved, ts);
                }
            }
        }
    }

    // 2. BAM (Background Activity Moderator — best-effort selon les droits de lecture)
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for bam_path in [
        "SYSTEM\\CurrentControlSet\\Services\\bam\\State\\UserSettings",
        "SYSTEM\\CurrentControlSet\\Services\\bam\\UserSettings",
    ] {
        let Ok(bam_root) = hklm.open_subkey_with_flags(bam_path, KEY_READ) else {
            continue;
        };
        for sid_sub in bam_root.enum_keys().flatten() {
            let Ok(sid_key) = bam_root.open_subkey_with_flags(&sid_sub, KEY_READ) else {
                continue;
            };
            for (val_name, reg_val) in sid_key.enum_values().flatten() {
                if !val_name.to_ascii_lowercase().ends_with(".exe") {
                    continue;
                }
                let Some(ts) = parse_bam_blob(&reg_val.bytes) else {
                    continue;
                };
                if let Some(suffix) = extract_bam_volume_suffix(&val_name) {
                    signals.record_volume_suffix(&suffix, ts);
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn collect_windows_registry_usage_signals(_signals: &mut UsageSignals) {}

/// Collecte l'ensemble des signaux de dernière utilisation sur la machine courante.
pub fn collect_local_usage_signals() -> UsageSignals {
    let mut signals = UsageSignals::default();
    let steam_roots = detect_steam_root_paths();
    collect_steam_localconfig_signals(&steam_roots, &mut signals);
    collect_windows_registry_usage_signals(&mut signals);
    signals
}

/// Retourne la date ISO la plus récente entre deux dates `YYYY-MM-DD`.
fn keep_newest_iso_date(current: Option<String>, candidate: Option<String>) -> Option<String> {
    match (current, candidate) {
        (Some(a), Some(b)) => Some(if b > a { b } else { a }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// Tente une estimation prudente via `accessed()` NTFS d'un `.exe` référencé par `display_icon`,
/// uniquement si `accessed` est strictement postérieur de plus de 24h à `modified` (signe d'exécution).
fn infer_last_used_from_exe_atime(display_icon: &str) -> Option<u64> {
    let (path_str, _) = parse_display_icon_spec(display_icon)?;
    if !path_str.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    let meta = fs::symlink_metadata(Path::new(&path_str)).ok()?;
    if !meta.is_file() || should_skip_entry_metadata(&meta) {
        return None;
    }
    let accessed = meta
        .accessed()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    let modified = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    if accessed > modified.saturating_add(86_400)
        && (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&accessed)
    {
        Some(accessed)
    } else {
        None
    }
}

/// Enrichit `last_used_at` sur une liste d'éléments à partir de `UsageSignals` pré-collectés.
/// Si `allow_fs_atime_fallback` est `true`, consulte également l'`atime` NTFS de l'exécutable `display_icon`.
pub fn enrich_items_with_usage(
    items: &mut [InstalledItem],
    signals: &UsageSignals,
    allow_fs_atime_fallback: bool,
) {
    // Pré-index pour recherche rapide par préfixe de dossier
    let exe_entries: Vec<(&str, u64)> = signals
        .exe_paths
        .iter()
        .map(|(k, &v)| (k.as_str(), v))
        .collect();
    let bam_entries: Vec<(&str, u64)> = signals
        .volume_suffixes
        .iter()
        .map(|(k, &v)| (k.as_str(), v))
        .collect();

    for item in items.iter_mut() {
        let mut best_ts: Option<u64> = None;

        // 1. Steam localconfig.vdf
        if let Some(app_id) = item.steam_app_id
            && let Some(&ts) = signals.steam_last_played.get(&app_id)
        {
            best_ts = Some(best_ts.map_or(ts, |cur| cur.max(ts)));
        }

        // 2. Match exact sur le binaire `display_icon` (UserAssist + BAM)
        if let Some(raw_icon) = item.display_icon.as_deref()
            && let Some((exe_path, _)) = parse_display_icon_spec(raw_icon)
        {
            let exe_lower = exe_path.to_ascii_lowercase();
            if let Some(&ts) = signals.exe_paths.get(&exe_lower) {
                best_ts = Some(best_ts.map_or(ts, |cur| cur.max(ts)));
            }
            if let Some(suffix) = exe_lower.get(2..)
                && let Some(&ts) = signals.volume_suffixes.get(suffix)
            {
                best_ts = Some(best_ts.map_or(ts, |cur| cur.max(ts)));
            }
        }

        // 3. Match par dossier d'installation sûr (ex. tous les `.exe` dans `install_location\...`)
        if let Some(loc) = item.install_location.as_deref()
            && is_safe_scannable_dir(loc)
        {
            let dir_prefix = format!("{}\\", loc.trim_end_matches('\\').to_ascii_lowercase());
            for &(exe, ts) in &exe_entries {
                if exe.starts_with(&dir_prefix) {
                    best_ts = Some(best_ts.map_or(ts, |cur| cur.max(ts)));
                }
            }
            if let Some(vol_prefix) = dir_prefix.get(2..) {
                for &(suffix, ts) in &bam_entries {
                    if suffix.starts_with(vol_prefix) {
                        best_ts = Some(best_ts.map_or(ts, |cur| cur.max(ts)));
                    }
                }
            }
        }

        // 4. Spotlight (macOS), pour les éléments installés sous forme de `.app`
        #[cfg(target_os = "macos")]
        if let Some(loc) = item.install_location.as_deref()
            && let Some(app) = crate::mac_bundle::app_of_item(&item.id, Path::new(loc))
            && let Some(ts) = crate::mac_bundle::last_used_unix_secs(&app)
            && (MIN_VALID_UNIX_SECS..=MAX_VALID_UNIX_SECS).contains(&ts)
        {
            best_ts = Some(best_ts.map_or(ts, |cur| cur.max(ts)));
        }

        // 5. Fallback prudent NTFS atime si aucun signal registre/Steam trouvé
        if best_ts.is_none()
            && item.last_used_at.is_none()
            && allow_fs_atime_fallback
            && let Some(raw_icon) = item.display_icon.as_deref()
            && let Some(ts) = infer_last_used_from_exe_atime(raw_icon)
        {
            best_ts = Some(ts);
        }

        if let Some(ts) = best_ts {
            let candidate_iso = unix_secs_to_iso_date(ts);
            item.last_used_at = keep_newest_iso_date(item.last_used_at.take(), candidate_iso);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};

    #[test]
    fn decodes_rot13_and_known_folder_guids() {
        // ROT13("C:\Program Files\App\app.exe") = "P:\Cebtenz Svyrf\Ncc\ncc.rkr"
        assert_eq!(
            rot13_decode("P:\\Cebtenz Svyrf\\Ncc\\ncc.rkr"),
            "C:\\Program Files\\App\\app.exe"
        );

        let expanded = expand_known_folder_guid_with_env(
            "{6D809377-6AF0-444B-8957-A3773F02200E}\\7-Zip\\7zFM.exe",
            "C:\\Program Files",
            "C:\\Program Files (x86)",
            "C:\\Users\\Test\\AppData\\Local",
            "C:\\Users\\Test\\AppData\\Roaming",
            "C:\\Users\\Test",
            "C:\\Windows",
        );
        assert_eq!(
            expanded.as_deref(),
            Some("C:\\Program Files\\7-Zip\\7zFM.exe")
        );

        assert_eq!(
            extract_bam_volume_suffix("\\Device\\HarddiskVolume3\\Program Files\\App\\app.exe")
                .as_deref(),
            Some("\\program files\\app\\app.exe")
        );
    }

    #[test]
    fn converts_windows_filetime_and_parses_userassist_and_bam_blobs() {
        // 2026-11-15T00:00:00Z = 1_794_700_800 Unix secs
        let unix_ts: u64 = 1_794_700_800;
        let filetime: u64 = (unix_ts + FILETIME_UNIX_EPOCH_DIFF_SECS) * HUNDRED_NANOS_PER_SEC;

        assert_eq!(filetime_to_unix_secs(filetime), Some(unix_ts));
        assert_eq!(filetime_to_unix_secs(0), None);

        let mut ua_blob = vec![0u8; 72];
        ua_blob[60..68].copy_from_slice(&filetime.to_le_bytes());
        assert_eq!(parse_userassist_blob(&ua_blob), Some(unix_ts));

        let mut bam_blob = vec![0u8; 24];
        bam_blob[0..8].copy_from_slice(&filetime.to_le_bytes());
        assert_eq!(parse_bam_blob(&bam_blob), Some(unix_ts));
    }

    #[test]
    fn parses_steam_localconfig_vdf_last_played() {
        let vdf = r#"
"UserLocalConfigStore"
{
    "Software"
    {
        "Valve"
        {
            "Steam"
            {
                "apps"
                {
                    "730"
                    {
                        "LastPlayed"        "1764288000"
                        "Playtime"          "4200"
                    }
                    "1091500"
                    {
                        "LastPlayed"        "0"
                    }
                    "440"
                    {
                        "LastPlayed"        "1735689600"
                    }
                }
            }
        }
    }
}
"#;

        let map = parse_steam_localconfig_last_played(vdf);
        assert_eq!(map.get(&730), Some(&1_764_288_000));
        assert_eq!(map.get(&440), Some(&1_735_689_600));
        assert!(!map.contains_key(&1_091_500));
    }

    #[test]
    fn enriches_items_from_steam_userassist_and_bam_keeping_newest_date() {
        let mut signals = UsageSignals::default();
        // 2026-11-28T00:00:00Z = 1_795_824_000
        signals.record_steam(730, 1_795_824_000);
        // 2026-10-15T00:00:00Z = 1_792_022_400
        signals.record_exe_path("C:\\Program Files\\7-Zip\\7zFM.exe", 1_792_022_400);
        // 2026-11-01T00:00:00Z = 1_793_491_200
        signals.record_volume_suffix("\\games\\epic\\orion\\bin\\orion.exe", 1_793_491_200);

        let mut items = vec![
            InstalledItem {
                id: "steam:730".to_string(),
                name: "Counter-Strike 2".to_string(),
                kind: ItemKind::Game,
                source: ItemSource::Steam,
                publisher: Some("Valve".to_string()),
                version: None,
                install_location: Some("D:\\SteamLibrary\\steamapps\\common\\CS2".to_string()),
                drive: Some("D:".to_string()),
                size_bytes: None,
                size_source: SizeSource::Unknown,
                install_date: Some("2025-01-01".to_string()),
                version_date: None,
                last_used_at: Some("2026-01-01".to_string()),
                uninstall_string: None,
                display_icon: None,
                icon_cache_path: None,
                steam_app_id: Some(730),
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            },
            InstalledItem {
                id: "reg:hklm64:7-Zip".to_string(),
                name: "7-Zip".to_string(),
                kind: ItemKind::Program,
                source: ItemSource::RegistryHklm64,
                publisher: Some("Igor Pavlov".to_string()),
                version: None,
                install_location: Some("C:\\Program Files\\7-Zip".to_string()),
                drive: Some("C:".to_string()),
                size_bytes: None,
                size_source: SizeSource::Unknown,
                install_date: Some("2025-05-01".to_string()),
                version_date: None,
                last_used_at: None,
                uninstall_string: None,
                display_icon: Some("\"C:\\Program Files\\7-Zip\\7zFM.exe\",0".to_string()),
                icon_cache_path: None,
                steam_app_id: None,
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            },
            InstalledItem {
                id: "launcher:epic:orion".to_string(),
                name: "Orion".to_string(),
                kind: ItemKind::Game,
                source: ItemSource::Launcher,
                publisher: Some("Epic Games".to_string()),
                version: None,
                install_location: Some("D:\\Games\\Epic\\Orion".to_string()),
                drive: Some("D:".to_string()),
                size_bytes: None,
                size_source: SizeSource::Unknown,
                install_date: None,
                version_date: None,
                last_used_at: None,
                uninstall_string: None,
                display_icon: None,
                icon_cache_path: None,
                steam_app_id: None,
                startup_impact: Default::default(),
                startup_entries: Vec::new(),
            },
        ];

        enrich_items_with_usage(&mut items, &signals, false);

        assert_eq!(items[0].last_used_at.as_deref(), Some("2026-11-28"));
        assert_eq!(items[1].last_used_at.as_deref(), Some("2026-10-15"));
        assert_eq!(items[2].last_used_at.as_deref(), Some("2026-11-01"));
    }
}
