//! Audit prudent et nettoyage réversible du Registre Windows (MOK-79).
//!
//! Périmètre volontairement **conservateur** (Windows uniquement) :
//! - Entrées `Uninstall` (HKCU, HKLM, WOW6432Node) dont l'exécutable de désinstallation et le
//!   dossier d'installation n'existent plus sur un **disque fixe monté** (hors MSI, composants
//!   système, lecteurs amovibles/réseau déconnectés).
//! - Entrées `App Paths` (HKCU, HKLM) pointant vers un exécutable absent d'un disque fixe (hors `C:\Windows`).
//! - Valeurs mortes dans `HKCU\...\MuiCache` et `HKCU\...\AppCompatFlags\Compatibility Assistant\Store`
//!   pointant vers des exécutables absents d'un disque fixe.
//!
//! Garde-fous :
//! - Identifiants opaques par session (`RegistryAuditStore`).
//! - Sauvegarde `.reg` officielle (`Windows Registry Editor Version 5.00`, UTF-16LE BOM) créée
//!   automatiquement avant toute suppression ; si la sauvegarde échoue, aucune suppression n'a lieu.
//! - Élévation UAC (`ShellExecuteExW` + `runas` sur `reg.exe`) uniquement pour les clés HKLM
//!   si l'accès direct est refusé.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Catégorie d'anomalie orpheline détectée dans le Registre Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryIssueCategory {
    UninstallOrphan,
    AppPathsOrphan,
    MuiCacheOrphan,
}

/// Entrée orpheline exposée au frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAuditEntry {
    pub id: String,
    pub category: RegistryIssueCategory,
    pub category_label: String,
    pub hive: String,
    pub key_path: String,
    pub value_name: Option<String>,
    pub display_name: String,
    pub missing_target: String,
    pub reason: String,
    pub requires_admin: bool,
}

/// Fichier de sauvegarde `.reg` présent dans le dossier des sauvegardes Mokuro.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryBackupInfo {
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub created_at: Option<String>,
}

/// Rapport d'audit du Registre.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAuditReport {
    pub supported: bool,
    pub entries: Vec<RegistryAuditEntry>,
    pub backups_dir: String,
    pub backups: Vec<RegistryBackupInfo>,
    pub scanned_keys: usize,
    pub duration_ms: u64,
}

/// Résultat d'une exécution de nettoyage avec sauvegarde `.reg`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryCleanResult {
    pub backup_path: String,
    pub removed_count: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
enum StoredRegistryTarget {
    #[cfg(windows)]
    Subkey { hklm: bool, subkey_path: String },
    #[cfg(windows)]
    Value {
        hklm: bool,
        subkey_path: String,
        value_name: String,
    },
    #[cfg(not(windows))]
    Unsupported,
}

/// Registre en mémoire des cibles de la dernière analyse (IDs opaques).
#[derive(Default)]
pub struct RegistryAuditStore {
    targets: Mutex<HashMap<String, StoredRegistryTarget>>,
}

impl RegistryAuditStore {
    fn replace(&self, map: HashMap<String, StoredRegistryTarget>) {
        if let Ok(mut guard) = self.targets.lock() {
            *guard = map;
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn get(&self, id: &str) -> Option<StoredRegistryTarget> {
        self.targets
            .lock()
            .ok()
            .and_then(|guard| guard.get(id).cloned())
    }
}

/// Dossier dédié aux sauvegardes `.reg` de Mokuro.
pub fn registry_backups_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("registry-backups")
}

/// Échappe une chaîne pour le format officiel `.reg` (`\` -> `\\`, `"` -> `\"`).
pub fn escape_reg_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// Formate un bloc `.reg` (`Windows Registry Editor Version 5.00`) à partir de sections texte.
pub fn format_reg_file_header(sections: &[String]) -> String {
    let mut out = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
    for section in sections {
        out.push_str(section);
        if !section.ends_with("\r\n\r\n") {
            out.push_str("\r\n\r\n");
        }
    }
    out
}

/// Encode un texte `.reg` en UTF-16LE avec BOM (`FF FE`), format natif de `regedit.exe`.
pub fn encode_utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + text.len() * 2);
    out.push(0xFF);
    out.push(0xFE);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// Vérifie qu'un nom de fichier de sauvegarde `.reg` est sûr (un seul segment, suffixe `.reg`).
pub fn is_safe_backup_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.ends_with(".reg")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Extrait un chemin d'exécutable Windows local strict (`X:\...\.exe`) depuis une chaîne
/// brute (UninstallString, App Paths, MuiCache). Refuse UNC, variables non résolues, outils
/// système (`msiexec`, `rundll32`, `cmd`, `powershell`, `C:\Windows\...`).
pub fn extract_candidate_local_exe(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower_full = trimmed.to_ascii_lowercase();
    if lower_full.contains("msiexec")
        || lower_full.contains("rundll32")
        || lower_full.contains("steam://")
        || lower_full.contains("cmd.exe")
        || lower_full.contains("powershell")
        || trimmed.starts_with("\\\\")
    {
        return None;
    }

    // Gère aussi le format MuiCache (`C:\...\app.exe.FriendlyAppName`)
    let exe = crate::startup::extract_command_executable(trimmed)?;
    let exe_lower = exe.to_ascii_lowercase();
    if !exe_lower.ends_with(".exe") {
        return None;
    }
    // Ne jamais toucher à ce qui pointe dans C:\Windows\
    if exe_lower.contains(":\\windows\\") {
        return None;
    }
    Some(exe)
}

/// Liste les fichiers `.reg` existants dans le dossier de sauvegardes, du plus récent au plus ancien.
pub fn list_registry_backups(backups_dir: &Path) -> Vec<RegistryBackupInfo> {
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return Vec::new();
    };
    let mut items: Vec<(u64, RegistryBackupInfo)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            continue;
        }
        let Some(file_name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if !is_safe_backup_filename(&file_name) {
            continue;
        }
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let created_at = (mtime_secs > 0).then(|| format_unix_secs_iso(mtime_secs));
        items.push((
            mtime_secs,
            RegistryBackupInfo {
                file_name,
                path: path.to_string_lossy().to_string(),
                size_bytes: meta.len(),
                created_at,
            },
        ));
    }
    items.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    items.into_iter().take(50).map(|(_, info)| info).collect()
}

fn format_unix_secs_iso(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}:{sec:02} UTC")
}

/// Lance l'audit prudent du Registre Windows.
pub fn scan_registry_audit(store: &RegistryAuditStore, app_data_dir: &Path) -> RegistryAuditReport {
    let backups_dir = registry_backups_dir(app_data_dir);

    #[cfg(windows)]
    {
        let started = std::time::Instant::now();
        let mut entries = Vec::new();
        let mut targets = HashMap::new();
        let scanned_keys = collect_windows_registry_issues(&mut entries, &mut targets);
        store.replace(targets);
        let backups = list_registry_backups(&backups_dir);

        RegistryAuditReport {
            supported: true,
            entries,
            backups_dir: backups_dir.to_string_lossy().to_string(),
            backups,
            scanned_keys,
            duration_ms: started.elapsed().as_millis() as u64,
        }
    }

    #[cfg(not(windows))]
    {
        store.replace(HashMap::new());
        let _ = StoredRegistryTarget::Unsupported;
        RegistryAuditReport {
            supported: false,
            entries: Vec::new(),
            backups_dir: backups_dir.to_string_lossy().to_string(),
            backups: Vec::new(),
            scanned_keys: 0,
            duration_ms: 0,
        }
    }
}

/// Sauvegarde en `.reg` puis supprime uniquement les entrées sélectionnées par leurs IDs opaques.
pub fn clean_registry_entries(
    store: &RegistryAuditStore,
    app_data_dir: &Path,
    ids: &[String],
) -> Result<RegistryCleanResult, String> {
    if ids.is_empty() {
        return Err("Aucune entrée sélectionnée pour le nettoyage.".to_string());
    }

    #[cfg(windows)]
    {
        execute_windows_registry_clean(store, app_data_dir, ids)
    }

    #[cfg(not(windows))]
    {
        let _ = (store, app_data_dir);
        Err("L'audit du Registre est uniquement disponible sous Windows.".to_string())
    }
}

/// Ouvre le dossier contenant les sauvegardes `.reg` dans l'Explorateur Windows.
pub fn open_registry_backups_dir(app_data_dir: &Path) -> Result<(), String> {
    let dir = registry_backups_dir(app_data_dir);
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Impossible de créer le dossier des sauvegardes : {e}"))?;

    #[cfg(windows)]
    {
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        std::process::Command::new(system_root.join("explorer.exe"))
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir l'Explorateur : {e}"))?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        Err(
            "Le dossier de sauvegardes Registre est uniquement disponible sous Windows."
                .to_string(),
        )
    }
}

/// Restaure un fichier `.reg` présent dans `<app_data_dir>/registry-backups` via `regedit.exe`
/// (qui affiche la confirmation native Windows avant d'importer les clés).
pub fn restore_registry_backup(app_data_dir: &Path, file_name: &str) -> Result<(), String> {
    if !is_safe_backup_filename(file_name) {
        return Err("Nom de fichier de sauvegarde .reg invalide.".to_string());
    }
    let dir = registry_backups_dir(app_data_dir);
    let candidate = dir.join(file_name);
    if !candidate.is_file() {
        return Err("Fichier de sauvegarde .reg introuvable.".to_string());
    }

    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW};
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        fn to_wide(s: &str) -> Vec<u16> {
            OsStr::new(s).encode_wide().chain(Some(0)).collect()
        }

        let regedit = format!(
            "{}\\regedit.exe",
            std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string())
        );
        let verb = to_wide("runas");
        let file = to_wide(&regedit);
        let param = to_wide(&format!("\"{}\"", candidate.to_string_lossy()));

        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = param.as_ptr();
        info.nShow = SW_SHOWNORMAL;

        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 {
            return Err("Restauration annulée ou autorisation UAC refusée.".to_string());
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        Err("La restauration .reg est uniquement disponible sous Windows.".to_string())
    }
}

// ---------------------------------------------------------------------------
// Implémentation Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn collect_fixed_drive_letters() -> std::collections::HashSet<char> {
    use std::collections::HashSet;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

    const DRIVE_FIXED: u32 = 3;
    let mut set = HashSet::new();
    for letter in 'A'..='Z' {
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if kind == DRIVE_FIXED {
            set.insert(letter.to_ascii_lowercase());
        }
    }
    set
}

#[cfg(windows)]
fn is_missing_on_fixed_drive(
    path_str: &str,
    fixed_drives: &std::collections::HashSet<char>,
) -> bool {
    let mut chars = path_str.chars();
    let Some(drive) = chars.next().map(|c| c.to_ascii_lowercase()) else {
        return false;
    };
    if chars.next() != Some(':') || !fixed_drives.contains(&drive) {
        // Lecteur amovible, réseau ou déconnecté : on ne signale jamais comme orphelin.
        return false;
    }
    !Path::new(path_str).exists()
}

#[cfg(windows)]
fn collect_windows_registry_issues(
    entries: &mut Vec<RegistryAuditEntry>,
    targets: &mut HashMap<String, StoredRegistryTarget>,
) -> usize {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let fixed_drives = collect_fixed_drive_letters();
    let mut scanned_keys = 0usize;
    let mut next_id = 1usize;

    // 1. Entrées Uninstall mortes (HKCU, HKLM, WOW6432Node)
    let uninstall_roots = [
        (
            HKEY_CURRENT_USER,
            false,
            "HKCU",
            "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            true,
            "HKLM",
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
        (
            HKEY_LOCAL_MACHINE,
            true,
            "HKLM",
            "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ),
    ];

    for (hive, is_hklm, hive_label, base_path) in uninstall_roots {
        let Ok(parent) = RegKey::predef(hive).open_subkey_with_flags(base_path, KEY_READ) else {
            continue;
        };
        for sub_name in parent.enum_keys().flatten() {
            scanned_keys += 1;
            let Ok(sub) = parent.open_subkey_with_flags(&sub_name, KEY_READ) else {
                continue;
            };
            // Ignorer composants système et paquets MSI gérés par Windows Installer
            if sub.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1
                || sub.get_value::<u32, _>("WindowsInstaller").unwrap_or(0) == 1
            {
                continue;
            }
            let Ok(display_name) = sub.get_value::<String, _>("DisplayName") else {
                continue;
            };
            let Some(display_name) = crate::models::clean_opt_string(Some(&display_name)) else {
                continue;
            };
            let Ok(uninstall_raw) = sub.get_value::<String, _>("UninstallString") else {
                continue;
            };
            let Some(uninstaller_exe) = extract_candidate_local_exe(&uninstall_raw) else {
                continue;
            };
            if !is_missing_on_fixed_drive(&uninstaller_exe, &fixed_drives) {
                continue;
            }
            // Double vérification conservatrice : si InstallLocation existe et contient encore des fichiers, on s'abstient.
            if let Ok(loc_raw) = sub.get_value::<String, _>("InstallLocation")
                && let Some(loc) = crate::models::normalize_path(&loc_raw)
            {
                let loc_path = Path::new(&loc);
                if loc_path.is_dir()
                    && fs::read_dir(loc_path)
                        .ok()
                        .and_then(|mut it| it.next())
                        .is_some()
                {
                    continue;
                }
            }

            let full_subkey = format!("{base_path}\\{sub_name}");
            let id = format!("reg-{next_id}");
            next_id += 1;

            targets.insert(
                id.clone(),
                StoredRegistryTarget::Subkey {
                    hklm: is_hklm,
                    subkey_path: full_subkey.clone(),
                },
            );
            entries.push(RegistryAuditEntry {
                id,
                category: RegistryIssueCategory::UninstallOrphan,
                category_label: "Entrée Uninstall orpheline".to_string(),
                hive: hive_label.to_string(),
                key_path: full_subkey,
                value_name: None,
                display_name,
                missing_target: uninstaller_exe,
                reason:
                    "Le programme de désinstallation référencé n'existe plus sur le disque fixe."
                        .to_string(),
                requires_admin: is_hklm,
            });
        }
    }

    // 2. App Paths morts (HKCU, HKLM)
    let app_paths_roots = [
        (
            HKEY_CURRENT_USER,
            false,
            "HKCU",
            "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths",
        ),
        (
            HKEY_LOCAL_MACHINE,
            true,
            "HKLM",
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
        ),
    ];

    for (hive, is_hklm, hive_label, base_path) in app_paths_roots {
        let Ok(parent) = RegKey::predef(hive).open_subkey_with_flags(base_path, KEY_READ) else {
            continue;
        };
        for sub_name in parent.enum_keys().flatten() {
            scanned_keys += 1;
            let Ok(sub) = parent.open_subkey_with_flags(&sub_name, KEY_READ) else {
                continue;
            };
            let Ok(default_raw) = sub.get_value::<String, _>("") else {
                continue;
            };
            let Some(target_exe) = extract_candidate_local_exe(&default_raw) else {
                continue;
            };
            if !is_missing_on_fixed_drive(&target_exe, &fixed_drives) {
                continue;
            }

            let full_subkey = format!("{base_path}\\{sub_name}");
            let id = format!("reg-{next_id}");
            next_id += 1;

            targets.insert(
                id.clone(),
                StoredRegistryTarget::Subkey {
                    hklm: is_hklm,
                    subkey_path: full_subkey.clone(),
                },
            );
            entries.push(RegistryAuditEntry {
                id,
                category: RegistryIssueCategory::AppPathsOrphan,
                category_label: "App Path mort".to_string(),
                hive: hive_label.to_string(),
                key_path: full_subkey,
                value_name: None,
                display_name: sub_name,
                missing_target: target_exe,
                reason:
                    "L'exécutable enregistré dans App Paths est introuvable sur le disque fixe."
                        .to_string(),
                requires_admin: is_hklm,
            });
        }
    }

    // 3. Valeurs mortes HKCU (MuiCache & Compatibility Assistant Store)
    let value_cache_paths = [
        "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache",
        "Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Compatibility Assistant\\Store",
    ];
    let mut cache_added = 0usize;
    const MAX_CACHE_ENTRIES: usize = 200;

    for subkey_path in value_cache_paths {
        let Ok(key) =
            RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(subkey_path, KEY_READ)
        else {
            continue;
        };
        for (val_name, _) in key.enum_values().flatten() {
            scanned_keys += 1;
            if cache_added >= MAX_CACHE_ENTRIES {
                break;
            }
            let Some(target_exe) = extract_candidate_local_exe(&val_name) else {
                continue;
            };
            if !is_missing_on_fixed_drive(&target_exe, &fixed_drives) {
                continue;
            }

            let display_name = Path::new(&target_exe)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| val_name.clone());

            let id = format!("reg-{next_id}");
            next_id += 1;
            cache_added += 1;

            targets.insert(
                id.clone(),
                StoredRegistryTarget::Value {
                    hklm: false,
                    subkey_path: subkey_path.to_string(),
                    value_name: val_name.clone(),
                },
            );
            entries.push(RegistryAuditEntry {
                id,
                category: RegistryIssueCategory::MuiCacheOrphan,
                category_label: "Cache Shell / Compatibilité mort".to_string(),
                hive: "HKCU".to_string(),
                key_path: subkey_path.to_string(),
                value_name: Some(val_name),
                display_name,
                missing_target: target_exe,
                reason: "Entrée de cache Windows référençant un exécutable supprimé.".to_string(),
                requires_admin: false,
            });
        }
    }

    scanned_keys
}

#[cfg(windows)]
fn format_reg_value_line(name: &str, value: &winreg::RegValue) -> String {
    use winreg::enums::RegType;

    let lhs = if name.is_empty() {
        "@".to_string()
    } else {
        format!("\"{}\"", escape_reg_string(name))
    };

    match value.vtype {
        RegType::REG_SZ => {
            let text = decode_reg_utf16_sz(&value.bytes);
            format!("{lhs}=\"{}\"", escape_reg_string(&text))
        }
        RegType::REG_DWORD => {
            let num = if value.bytes.len() >= 4 {
                u32::from_le_bytes([
                    value.bytes[0],
                    value.bytes[1],
                    value.bytes[2],
                    value.bytes[3],
                ])
            } else {
                0
            };
            format!("{lhs}=dword:{num:08x}")
        }
        RegType::REG_BINARY => {
            format!("{lhs}=hex:{}", format_hex_bytes(&value.bytes))
        }
        RegType::REG_EXPAND_SZ => {
            format!("{lhs}=hex(2):{}", format_hex_bytes(&value.bytes))
        }
        RegType::REG_MULTI_SZ => {
            format!("{lhs}=hex(7):{}", format_hex_bytes(&value.bytes))
        }
        RegType::REG_QWORD => {
            format!("{lhs}=hex(b):{}", format_hex_bytes(&value.bytes))
        }
        _ => {
            format!("{lhs}=hex:{}", format_hex_bytes(&value.bytes))
        }
    }
}

#[cfg(windows)]
fn decode_reg_utf16_sz(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(windows)]
fn format_hex_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(windows)]
fn export_subkey_to_reg_sections(
    hive: winreg::HKEY,
    hive_full: &str,
    subkey_path: &str,
    depth: usize,
    out: &mut Vec<String>,
) {
    use winreg::RegKey;
    use winreg::enums::KEY_READ;

    if depth > 4 {
        return;
    }
    let Ok(key) = RegKey::predef(hive).open_subkey_with_flags(subkey_path, KEY_READ) else {
        return;
    };

    let mut lines = vec![format!("[{hive_full}\\{subkey_path}]")];
    for (name, val) in key.enum_values().flatten() {
        lines.push(format_reg_value_line(&name, &val));
    }
    out.push(lines.join("\r\n"));

    for child_name in key.enum_keys().flatten() {
        let child_path = format!("{subkey_path}\\{child_name}");
        export_subkey_to_reg_sections(hive, hive_full, &child_path, depth + 1, out);
    }
}

#[cfg(windows)]
fn export_single_value_to_reg_section(
    hive: winreg::HKEY,
    hive_full: &str,
    subkey_path: &str,
    value_name: &str,
) -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::KEY_READ;

    let key = RegKey::predef(hive)
        .open_subkey_with_flags(subkey_path, KEY_READ)
        .ok()?;
    let val = key.get_raw_value(value_name).ok()?;
    Some(format!(
        "[{hive_full}\\{subkey_path}]\r\n{}",
        format_reg_value_line(value_name, &val)
    ))
}

#[cfg(windows)]
fn execute_windows_registry_clean(
    store: &RegistryAuditStore,
    app_data_dir: &Path,
    ids: &[String],
) -> Result<RegistryCleanResult, String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE};

    let mut resolved: Vec<StoredRegistryTarget> = Vec::new();
    for id in ids {
        let target = store.get(id).ok_or_else(|| {
            format!("Entrée Registre inconnue ({id}). Relancez l'audit avant de nettoyer.")
        })?;
        resolved.push(target);
    }

    // 1. Créer la sauvegarde .reg AVANT toute suppression.
    let mut reg_sections: Vec<String> = Vec::new();
    for target in &resolved {
        match target {
            StoredRegistryTarget::Subkey { hklm, subkey_path } => {
                let (hive, hive_full) = if *hklm {
                    (HKEY_LOCAL_MACHINE, "HKEY_LOCAL_MACHINE")
                } else {
                    (HKEY_CURRENT_USER, "HKEY_CURRENT_USER")
                };
                export_subkey_to_reg_sections(hive, hive_full, subkey_path, 0, &mut reg_sections);
            }
            StoredRegistryTarget::Value {
                hklm,
                subkey_path,
                value_name,
            } => {
                let (hive, hive_full) = if *hklm {
                    (HKEY_LOCAL_MACHINE, "HKEY_LOCAL_MACHINE")
                } else {
                    (HKEY_CURRENT_USER, "HKEY_CURRENT_USER")
                };
                if let Some(sec) =
                    export_single_value_to_reg_section(hive, hive_full, subkey_path, value_name)
                {
                    reg_sections.push(sec);
                }
            }
        }
    }

    if reg_sections.is_empty() {
        return Err(
            "Impossible de lire les clés sélectionnées pour créer la sauvegarde .reg ; nettoyage annulé."
                .to_string(),
        );
    }

    let backups_dir = registry_backups_dir(app_data_dir);
    fs::create_dir_all(&backups_dir)
        .map_err(|e| format!("Impossible de créer le dossier de sauvegarde .reg : {e}"))?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup_path = backups_dir.join(format!("mokuro-registry-backup-{stamp}.reg"));
    let reg_text = format_reg_file_header(&reg_sections);
    let encoded = encode_utf16le_with_bom(&reg_text);
    fs::write(&backup_path, encoded)
        .map_err(|e| format!("Échec d'écriture de la sauvegarde .reg (nettoyage annulé) : {e}"))?;

    // 2. Suppression des clés / valeurs validées.
    let mut removed_count = 0usize;
    let mut errors = Vec::new();

    for target in &resolved {
        let res = match target {
            StoredRegistryTarget::Subkey { hklm, subkey_path } => {
                let hive = if *hklm {
                    HKEY_LOCAL_MACHINE
                } else {
                    HKEY_CURRENT_USER
                };
                match RegKey::predef(hive).delete_subkey_all(subkey_path) {
                    Ok(()) => Ok(()),
                    Err(err) if *hklm && err.kind() == std::io::ErrorKind::PermissionDenied => {
                        delete_hklm_subkey_elevated(subkey_path)
                    }
                    Err(err) => Err(format!("Impossible de supprimer {subkey_path} : {err}")),
                }
            }
            StoredRegistryTarget::Value {
                hklm,
                subkey_path,
                value_name,
            } => {
                let hive = if *hklm {
                    HKEY_LOCAL_MACHINE
                } else {
                    HKEY_CURRENT_USER
                };
                RegKey::predef(hive)
                    .open_subkey_with_flags(subkey_path, KEY_SET_VALUE)
                    .and_then(|key| key.delete_value(value_name))
                    .map_err(|err| {
                        format!("Impossible de supprimer la valeur {value_name} : {err}")
                    })
            }
        };

        match res {
            Ok(()) => removed_count += 1,
            Err(msg) => errors.push(msg),
        }
    }

    Ok(RegistryCleanResult {
        backup_path: backup_path.to_string_lossy().to_string(),
        removed_count,
        errors,
    })
}

#[cfg(windows)]
fn delete_hklm_subkey_elevated(subkey_path: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    if subkey_path.contains('"') || subkey_path.chars().any(char::is_control) {
        return Err("Chemin de clé Registre invalide.".to_string());
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let reg_exe = format!("{}\\reg.exe", crate::actions::system_dir());
    let verb = to_wide("runas");
    let file = to_wide(&reg_exe);
    let params = to_wide(&format!("delete \"HKLM\\{subkey_path}\" /f"));

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;

    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        return Err("Autorisation administrateur (UAC) refusée pour la clé HKLM.".to_string());
    }

    if !info.hProcess.is_null() {
        let wait = unsafe { WaitForSingleObject(info.hProcess, 30_000) };
        let mut exit_code: u32 = 1;
        let got = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) };
        unsafe { CloseHandle(info.hProcess) };
        if wait != 0 {
            return Err("Délai dépassé lors de la suppression HKLM.".to_string());
        }
        if got == 0 || exit_code != 0 {
            return Err(format!("reg.exe delete a échoué (code {exit_code})."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_encodes_reg_backup_as_utf16le_with_bom() {
        assert_eq!(
            escape_reg_string("C:\\Program Files\\App \"Test\""),
            "C:\\\\Program Files\\\\App \\\"Test\\\""
        );
        let text = format_reg_file_header(&[
            "[HKEY_CURRENT_USER\\Software\\Demo]\r\n\"Path\"=\"C:\\\\Demo\"".to_string(),
        ]);
        assert!(text.starts_with("Windows Registry Editor Version 5.00\r\n\r\n"));
        let bytes = encode_utf16le_with_bom(&text);
        assert_eq!(&bytes[0..2], &[0xFF, 0xFE]);
        assert!(bytes.len() > 20);
    }

    #[test]
    fn filters_out_system_msi_unc_and_windows_executables() {
        assert!(extract_candidate_local_exe("msiexec.exe /X{1234}").is_none());
        assert!(extract_candidate_local_exe("\\\\server\\share\\uninst.exe").is_none());
        assert!(extract_candidate_local_exe("C:\\Windows\\System32\\rundll32.exe foo").is_none());
        assert!(extract_candidate_local_exe("steam://uninstall/730").is_none());
        assert_eq!(
            extract_candidate_local_exe("\"D:\\Apps\\OldTool\\unins000.exe\" /SILENT").as_deref(),
            Some("D:\\Apps\\OldTool\\unins000.exe")
        );
        assert_eq!(
            extract_candidate_local_exe("C:\\Apps\\Demo\\demo.exe.FriendlyAppName").as_deref(),
            Some("C:\\Apps\\Demo\\demo.exe")
        );
    }

    #[test]
    fn validates_backup_filenames_strictly() {
        assert!(is_safe_backup_filename(
            "mokuro-registry-backup-1700000000.reg"
        ));
        assert!(!is_safe_backup_filename("../evil.reg"));
        assert!(!is_safe_backup_filename("sub\\backup.reg"));
        assert!(!is_safe_backup_filename("backup.exe"));
        assert!(!is_safe_backup_filename(""));
    }

    #[test]
    fn rejects_empty_clean_request_and_lists_backups_safely() {
        let store = RegistryAuditStore::default();
        let temp = std::env::temp_dir().join(format!("mokuro-reg-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let backups = registry_backups_dir(&temp);
        fs::create_dir_all(&backups).expect("create dir");
        fs::write(backups.join("mokuro-registry-backup-1.reg"), b"test").expect("write reg");
        fs::write(backups.join("ignore.txt"), b"txt").expect("write txt");

        let listed = list_registry_backups(&backups);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].file_name, "mokuro-registry-backup-1.reg");

        assert!(clean_registry_entries(&store, &temp, &[]).is_err());
        let _ = fs::remove_dir_all(&temp);
    }
}
