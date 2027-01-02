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
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fs_guard::should_skip_entry_metadata;

/// Profondeur maximale d'export récursif d'une sous-clé (au-delà, l'export échoue et bloque la suppression).
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_EXPORT_DEPTH: usize = 32;
/// Taille maximale d'un fichier `.reg` relu lors d'une restauration (16 Mo).
const MAX_RESTORE_REG_BYTES: usize = 16 * 1024 * 1024;
const REG_HEADER_LINE: &str = "Windows Registry Editor Version 5.00";
const MOKURO_CHECKSUM_PREFIX: &str = "; mokuro-backup-v1 sha256=";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegHive {
    Hkcu,
    Hklm,
}

impl RegHive {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn full_name(self) -> &'static str {
        match self {
            Self::Hkcu => "HKEY_CURRENT_USER",
            Self::Hklm => "HKEY_LOCAL_MACHINE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct ParsedRegValue {
    name: String,
    vtype: u32,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct ParsedRegSection {
    hive: RegHive,
    subkey: String,
    values: Vec<ParsedRegValue>,
}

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
    Subkey {
        category: RegistryIssueCategory,
        hklm: bool,
        subkey_path: String,
    },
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

fn compute_sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Formate un bloc `.reg` (`Windows Registry Editor Version 5.00`) à partir de sections texte,
/// avec une ligne de commentaire d'empreinte SHA-256 vérifiée à la restauration (MOK-99).
pub fn format_reg_file_header(sections: &[String]) -> String {
    let mut body = String::new();
    for section in sections {
        body.push_str(section);
        if !section.ends_with("\r\n\r\n") {
            body.push_str("\r\n\r\n");
        }
    }
    let checksum = compute_sha256_hex(&body);
    format!("{REG_HEADER_LINE}\r\n{MOKURO_CHECKSUM_PREFIX}{checksum}\r\n\r\n{body}")
}

/// Décode un fichier `.reg` UTF-16LE avec BOM (`FF FE`).
pub fn decode_utf16le_with_bom(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 2
        || bytes[0] != 0xFF
        || bytes[1] != 0xFE
        || !(bytes.len() - 2).is_multiple_of(2)
    {
        return Err("Format .reg non reconnu (encodage UTF-16LE avec BOM attendu).".to_string());
    }
    let units: Vec<u16> = bytes[2..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16(&units)
        .map_err(|_| "Contenu .reg invalide (séquence UTF-16 corrompue).".to_string())
}

/// Vérifie qu'une section `[HIVE\subkey]` appartient strictement aux familles de clés que
/// l'audit Mokuro est autorisé à traiter (MOK-99).
fn is_allowed_audit_section(hive: RegHive, subkey: &str) -> bool {
    if subkey.is_empty()
        || subkey.starts_with('\\')
        || subkey.ends_with('\\')
        || subkey.contains("\\\\")
        || subkey.contains('[')
        || subkey.contains(']')
        || subkey.chars().any(char::is_control)
    {
        return false;
    }
    let lower = subkey.to_ascii_lowercase();
    let has_child_under = |prefix: &str| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('\\'))
    };
    match hive {
        RegHive::Hkcu => {
            has_child_under("software\\microsoft\\windows\\currentversion\\uninstall\\")
                || has_child_under("software\\microsoft\\windows\\currentversion\\app paths\\")
                || lower
                    == "software\\classes\\local settings\\software\\microsoft\\windows\\shell\\muicache"
                || lower
                    == "software\\microsoft\\windows nt\\currentversion\\appcompatflags\\compatibility assistant\\store"
        }
        RegHive::Hklm => {
            has_child_under("software\\microsoft\\windows\\currentversion\\uninstall\\")
                || has_child_under(
                    "software\\wow6432node\\microsoft\\windows\\currentversion\\uninstall\\",
                )
                || has_child_under("software\\microsoft\\windows\\currentversion\\app paths\\")
        }
    }
}

fn unescape_reg_quoted(raw: &str) -> Result<String, String> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| "Chaîne .reg mal formée.".to_string())?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => return Err("Échappement incomplet dans une chaîne .reg.".to_string()),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn encode_reg_sz_bytes(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0u16)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn parse_hex_bytes(raw: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        let b = u8::from_str_radix(token, 16)
            .map_err(|_| format!("Octet hexadécimal invalide dans le fichier .reg : {token}"))?;
        out.push(b);
    }
    Ok(out)
}

fn split_reg_value_line(line: &str) -> Result<(String, &str), String> {
    if let Some(rest) = line.strip_prefix("@=") {
        return Ok((String::new(), rest));
    }
    if !line.starts_with('"') {
        return Err(format!("Ligne de valeur .reg invalide : {line}"));
    }
    let mut escaped = false;
    for (idx, ch) in line.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            let name = unescape_reg_quoted(&line[..=idx])?;
            let rhs = line[idx + 1..]
                .strip_prefix('=')
                .ok_or_else(|| format!("Séparateur '=' manquant dans la valeur .reg : {line}"))?;
            return Ok((name, rhs));
        }
    }
    Err(format!(
        "Guillemet fermant manquant dans la valeur .reg : {line}"
    ))
}

fn parse_reg_value(line: &str) -> Result<ParsedRegValue, String> {
    let (name, rhs) = split_reg_value_line(line)?;
    let rhs = rhs.trim();
    if rhs == "-" {
        return Err(
            "Directive de suppression de valeur interdite dans une sauvegarde.".to_string(),
        );
    }
    if rhs.starts_with('"') {
        let text = unescape_reg_quoted(rhs)?;
        return Ok(ParsedRegValue {
            name,
            vtype: 1, // REG_SZ
            bytes: encode_reg_sz_bytes(&text),
        });
    }
    if let Some(hex_num) = rhs.strip_prefix("dword:") {
        let num = u32::from_str_radix(hex_num.trim(), 16)
            .map_err(|_| format!("Valeur DWORD invalide dans le fichier .reg : {rhs}"))?;
        return Ok(ParsedRegValue {
            name,
            vtype: 4, // REG_DWORD
            bytes: num.to_le_bytes().to_vec(),
        });
    }
    if let Some(hex_data) = rhs.strip_prefix("hex:") {
        return Ok(ParsedRegValue {
            name,
            vtype: 3, // REG_BINARY
            bytes: parse_hex_bytes(hex_data)?,
        });
    }
    if let Some(rest) = rhs.strip_prefix("hex(") {
        let (type_hex, hex_data) = rest
            .split_once("):")
            .ok_or_else(|| format!("Type hex(N) invalide dans le fichier .reg : {rhs}"))?;
        let vtype = u32::from_str_radix(type_hex.trim(), 16)
            .map_err(|_| format!("Code de type Registre invalide : {type_hex}"))?;
        return Ok(ParsedRegValue {
            name,
            vtype,
            bytes: parse_hex_bytes(hex_data)?,
        });
    }
    Err(format!("Type de valeur .reg non pris en charge : {rhs}"))
}

/// Relit, vérifie l'intégrité (SHA-256) et valide le périmètre de toutes les sections d'un
/// fichier `.reg` généré par Mokuro (MOK-99).
fn parse_and_validate_reg_backup(raw_bytes: &[u8]) -> Result<Vec<ParsedRegSection>, String> {
    if raw_bytes.len() > MAX_RESTORE_REG_BYTES {
        return Err("Fichier de sauvegarde .reg trop volumineux.".to_string());
    }
    let text = decode_utf16le_with_bom(raw_bytes)?;
    let after_header = text
        .strip_prefix(REG_HEADER_LINE)
        .and_then(|s| s.strip_prefix("\r\n"))
        .ok_or_else(|| "En-tête .reg Windows Registry Editor Version 5.00 manquant.".to_string())?;
    let (checksum_line, rest) = after_header.split_once("\r\n\r\n").ok_or_else(|| {
        "Sauvegarde .reg non reconnue ou modifiée (empreinte d'intégrité absente).".to_string()
    })?;
    let expected_hash = checksum_line
        .strip_prefix(MOKURO_CHECKSUM_PREFIX)
        .ok_or_else(|| {
            "Sauvegarde .reg non reconnue ou modifiée (empreinte d'intégrité absente).".to_string()
        })?;
    if expected_hash.len() != 64 || !expected_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Empreinte d'intégrité de la sauvegarde .reg invalide.".to_string());
    }
    let actual_hash = compute_sha256_hex(rest);
    if !actual_hash.eq_ignore_ascii_case(expected_hash) {
        return Err(
            "La sauvegarde .reg a été modifiée depuis sa création par Mokuro : restauration refusée."
                .to_string(),
        );
    }

    // Recompose les éventuelles lignes continuées par `\` en fin de ligne.
    let mut logical_lines: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    for raw_line in rest.split("\r\n") {
        let trimmed = raw_line.trim();
        if let Some(mut buf) = pending.take() {
            if let Some(continued) = trimmed.strip_suffix('\\') {
                buf.push_str(continued.trim());
                pending = Some(buf);
            } else {
                buf.push_str(trimmed);
                logical_lines.push(buf);
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if let Some(continued) = trimmed.strip_suffix('\\') {
            pending = Some(continued.to_string());
        } else {
            logical_lines.push(trimmed.to_string());
        }
    }
    if pending.is_some() {
        return Err("Continuation de ligne incomplète dans le fichier .reg.".to_string());
    }

    let mut sections: Vec<ParsedRegSection> = Vec::new();
    let mut current: Option<ParsedRegSection> = None;

    for line in logical_lines {
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some(sec) = current.take() {
                sections.push(sec);
            }
            if inner.starts_with('-') {
                return Err(
                    "Directive de suppression de clé interdite dans une sauvegarde .reg."
                        .to_string(),
                );
            }
            let (hive_name, subkey) = inner
                .split_once('\\')
                .ok_or_else(|| format!("Section .reg invalide : [{inner}]"))?;
            let hive = if hive_name.eq_ignore_ascii_case("HKEY_CURRENT_USER") {
                RegHive::Hkcu
            } else if hive_name.eq_ignore_ascii_case("HKEY_LOCAL_MACHINE") {
                RegHive::Hklm
            } else {
                return Err(format!(
                    "Ruche Registre hors périmètre refusée : {hive_name}"
                ));
            };
            if !is_allowed_audit_section(hive, subkey) {
                return Err(format!(
                    "Clé Registre hors périmètre de l'audit Mokuro refusée : {hive_name}\\{subkey}"
                ));
            }
            current = Some(ParsedRegSection {
                hive,
                subkey: subkey.to_string(),
                values: Vec::new(),
            });
        } else {
            let sec = current
                .as_mut()
                .ok_or_else(|| "Valeur .reg rencontrée avant toute section de clé.".to_string())?;
            sec.values.push(parse_reg_value(&line)?);
        }
    }
    if let Some(sec) = current {
        sections.push(sec);
    }
    if sections.is_empty() {
        return Err("La sauvegarde .reg ne contient aucune clé à restaurer.".to_string());
    }
    Ok(sections)
}

/// Écrit une sauvegarde `.reg` dans un fichier unique (`create_new` + compteur si même seconde).
#[cfg_attr(not(windows), allow(dead_code))]
fn write_unique_backup_file(
    backups_dir: &Path,
    stamp: u64,
    encoded: &[u8],
) -> Result<PathBuf, String> {
    fs::create_dir_all(backups_dir)
        .map_err(|e| format!("Impossible de créer le dossier de sauvegarde .reg : {e}"))?;
    for attempt in 1..=1000u32 {
        let name = if attempt == 1 {
            format!("mokuro-registry-backup-{stamp}.reg")
        } else {
            format!("mokuro-registry-backup-{stamp}-{attempt}.reg")
        };
        let path = backups_dir.join(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(encoded).map_err(|e| {
                    let _ = fs::remove_file(&path);
                    format!("Échec d'écriture de la sauvegarde .reg (nettoyage annulé) : {e}")
                })?;
                return Ok(path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "Échec de création de la sauvegarde .reg (nettoyage annulé) : {err}"
                ));
            }
        }
    }
    Err("Impossible d'attribuer un nom unique à la sauvegarde .reg.".to_string())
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
        let explorer = format!("{}\\explorer.exe", crate::actions::windows_dir());
        std::process::Command::new(explorer)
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

/// Restaure un fichier `.reg` présent dans `<app_data_dir>/registry-backups` après validation
/// complète de son intégrité (SHA-256) et de son périmètre (MOK-99) :
/// - les sections `HKCU` sont restaurées directement dans le processus sans élévation UAC ;
/// - les sections `HKLM` sont restaurées directement si le processus est déjà élevé, sinon
///   importées depuis une copie validée créée en exclusif et maintenue verrouillée sans partage
///   en écriture pendant l'exécution de `regedit.exe` (résolu via `actions::windows_dir()`).
pub fn restore_registry_backup(app_data_dir: &Path, file_name: &str) -> Result<(), String> {
    if !is_safe_backup_filename(file_name) {
        return Err("Nom de fichier de sauvegarde .reg invalide.".to_string());
    }
    let dir = registry_backups_dir(app_data_dir);
    let candidate = dir.join(file_name);
    let meta = fs::symlink_metadata(&candidate)
        .map_err(|_| "Fichier de sauvegarde .reg introuvable.".to_string())?;
    if !meta.is_file() || should_skip_entry_metadata(&meta) {
        return Err("Fichier de sauvegarde .reg invalide ou lien symbolique refusé.".to_string());
    }
    if meta.len() as usize > MAX_RESTORE_REG_BYTES {
        return Err("Fichier de sauvegarde .reg trop volumineux.".to_string());
    }
    let raw_bytes =
        fs::read(&candidate).map_err(|e| format!("Impossible de lire la sauvegarde .reg : {e}"))?;
    let sections = parse_and_validate_reg_backup(&raw_bytes)?;

    #[cfg(windows)]
    {
        restore_validated_sections_windows(&sections)
    }

    #[cfg(not(windows))]
    {
        let _ = sections;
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
                    category: RegistryIssueCategory::UninstallOrphan,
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
                    category: RegistryIssueCategory::AppPathsOrphan,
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
fn reg_type_to_u32(vtype: &winreg::enums::RegType) -> u32 {
    use winreg::enums::RegType;
    match vtype {
        RegType::REG_NONE => 0,
        RegType::REG_SZ => 1,
        RegType::REG_EXPAND_SZ => 2,
        RegType::REG_BINARY => 3,
        RegType::REG_DWORD => 4,
        RegType::REG_DWORD_BIG_ENDIAN => 5,
        RegType::REG_LINK => 6,
        RegType::REG_MULTI_SZ => 7,
        RegType::REG_RESOURCE_LIST => 8,
        RegType::REG_FULL_RESOURCE_DESCRIPTOR => 9,
        RegType::REG_RESOURCE_REQUIREMENTS_LIST => 10,
        RegType::REG_QWORD => 11,
    }
}

#[cfg(windows)]
fn u32_to_reg_type(code: u32) -> Result<winreg::enums::RegType, String> {
    use winreg::enums::RegType;
    match code {
        0 => Ok(RegType::REG_NONE),
        1 => Ok(RegType::REG_SZ),
        2 => Ok(RegType::REG_EXPAND_SZ),
        3 => Ok(RegType::REG_BINARY),
        4 => Ok(RegType::REG_DWORD),
        5 => Ok(RegType::REG_DWORD_BIG_ENDIAN),
        6 => Ok(RegType::REG_LINK),
        7 => Ok(RegType::REG_MULTI_SZ),
        8 => Ok(RegType::REG_RESOURCE_LIST),
        9 => Ok(RegType::REG_FULL_RESOURCE_DESCRIPTOR),
        10 => Ok(RegType::REG_RESOURCE_REQUIREMENTS_LIST),
        11 => Ok(RegType::REG_QWORD),
        other => Err(format!(
            "Type de valeur Registre non pris en charge (0x{other:x})."
        )),
    }
}

#[cfg(windows)]
fn format_reg_value_line(name: &str, value: &winreg::RegValue) -> Result<String, String> {
    use winreg::enums::RegType;

    if name.contains('\r') || name.contains('\n') || name.contains('\0') {
        return Err("Nom de valeur Registre non représentable dans un fichier .reg.".to_string());
    }
    let lhs = if name.is_empty() {
        "@".to_string()
    } else {
        format!("\"{}\"", escape_reg_string(name))
    };

    match value.vtype {
        RegType::REG_SZ => {
            if let Some(text) = decode_clean_single_line_utf16_sz(&value.bytes) {
                Ok(format!("{lhs}=\"{}\"", escape_reg_string(&text)))
            } else {
                // Préserve à l'octet près les chaînes multi-lignes (\r/\n) ou encodages non standards.
                Ok(format!("{lhs}=hex(1):{}", format_hex_bytes(&value.bytes)))
            }
        }
        RegType::REG_DWORD => {
            if value.bytes.len() == 4 {
                let num = u32::from_le_bytes([
                    value.bytes[0],
                    value.bytes[1],
                    value.bytes[2],
                    value.bytes[3],
                ]);
                Ok(format!("{lhs}=dword:{num:08x}"))
            } else {
                Ok(format!("{lhs}=hex(4):{}", format_hex_bytes(&value.bytes)))
            }
        }
        RegType::REG_BINARY => Ok(format!("{lhs}=hex:{}", format_hex_bytes(&value.bytes))),
        ref other => {
            let code = reg_type_to_u32(other);
            Ok(format!(
                "{lhs}=hex({code:x}):{}",
                format_hex_bytes(&value.bytes)
            ))
        }
    }
}

/// Retourne `Some(text)` uniquement si `bytes` est une chaîne UTF-16LE propre terminée par un
/// unique NUL et ne contenant ni `\r`, ni `\n`, ni `\0` interne.
#[cfg(windows)]
fn decode_clean_single_line_utf16_sz(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    if *units.last()? != 0 {
        return None;
    }
    let body = &units[..units.len() - 1];
    if body.contains(&0) {
        return None;
    }
    let text = String::from_utf16(body).ok()?;
    if text.contains('\r') || text.contains('\n') {
        return None;
    }
    Some(text)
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
fn is_valid_reg_section_path(subkey_path: &str) -> bool {
    !subkey_path.is_empty()
        && !subkey_path.contains('[')
        && !subkey_path.contains(']')
        && !subkey_path.contains('\r')
        && !subkey_path.contains('\n')
        && !subkey_path.contains('\0')
}

#[cfg(windows)]
fn export_subkey_to_reg_sections(
    hive: winreg::HKEY,
    hive_full: &str,
    subkey_path: &str,
    depth: usize,
    out: &mut Vec<String>,
) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::KEY_READ;

    if depth > MAX_EXPORT_DEPTH {
        return Err(format!(
            "Export .reg refusé : la clé {hive_full}\\{subkey_path} dépasse la profondeur maximale ({MAX_EXPORT_DEPTH})."
        ));
    }
    if !is_valid_reg_section_path(subkey_path) {
        return Err(format!(
            "Export .reg refusé : nom de clé non représentable ({hive_full}\\{subkey_path})."
        ));
    }
    let key = RegKey::predef(hive)
        .open_subkey_with_flags(subkey_path, KEY_READ)
        .map_err(|e| {
            format!(
                "Impossible de lire la clé {hive_full}\\{subkey_path} pour la sauvegarde .reg : {e}"
            )
        })?;

    let mut lines = vec![format!("[{hive_full}\\{subkey_path}]")];
    for val_res in key.enum_values() {
        let (name, val) = val_res.map_err(|e| {
            format!("Impossible de lire une valeur de {hive_full}\\{subkey_path} : {e}")
        })?;
        lines.push(format_reg_value_line(&name, &val)?);
    }
    out.push(lines.join("\r\n"));

    for child_res in key.enum_keys() {
        let child_name = child_res.map_err(|e| {
            format!("Impossible d'énumérer les sous-clés de {hive_full}\\{subkey_path} : {e}")
        })?;
        let child_path = format!("{subkey_path}\\{child_name}");
        export_subkey_to_reg_sections(hive, hive_full, &child_path, depth + 1, out)?;
    }
    Ok(())
}

#[cfg(windows)]
fn export_single_value_to_reg_section(
    hive: winreg::HKEY,
    hive_full: &str,
    subkey_path: &str,
    value_name: &str,
) -> Result<String, String> {
    use winreg::RegKey;
    use winreg::enums::KEY_READ;

    if !is_valid_reg_section_path(subkey_path) {
        return Err(format!(
            "Export .reg refusé : nom de clé non représentable ({hive_full}\\{subkey_path})."
        ));
    }
    let key = RegKey::predef(hive)
        .open_subkey_with_flags(subkey_path, KEY_READ)
        .map_err(|e| {
            format!(
                "Impossible de lire la clé {hive_full}\\{subkey_path} pour la sauvegarde .reg : {e}"
            )
        })?;
    let val = key.get_raw_value(value_name).map_err(|e| {
        format!("Impossible de lire la valeur {value_name} dans {hive_full}\\{subkey_path} : {e}")
    })?;
    Ok(format!(
        "[{hive_full}\\{subkey_path}]\r\n{}",
        format_reg_value_line(value_name, &val)?
    ))
}

/// Revalide juste avant suppression qu'une entrée est toujours orpheline (MOK-99).
#[cfg(windows)]
fn revalidate_target_is_still_orphan(
    target: &StoredRegistryTarget,
    fixed_drives: &std::collections::HashSet<char>,
) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    match target {
        StoredRegistryTarget::Subkey {
            category,
            hklm,
            subkey_path,
        } => {
            let hive = if *hklm {
                HKEY_LOCAL_MACHINE
            } else {
                HKEY_CURRENT_USER
            };
            let sub = RegKey::predef(hive)
                .open_subkey_with_flags(subkey_path, KEY_READ)
                .map_err(|_| format!("Clé déjà absente ou inaccessible : {subkey_path}"))?;
            match category {
                RegistryIssueCategory::UninstallOrphan => {
                    if sub.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1
                        || sub.get_value::<u32, _>("WindowsInstaller").unwrap_or(0) == 1
                    {
                        return Err(format!(
                            "Entrée ignorée (composant système ou MSI) : {subkey_path}"
                        ));
                    }
                    let uninstall_raw = sub
                        .get_value::<String, _>("UninstallString")
                        .map_err(|_| format!("UninstallString absente : {subkey_path}"))?;
                    let exe = extract_candidate_local_exe(&uninstall_raw)
                        .ok_or_else(|| format!("UninstallString non éligible : {subkey_path}"))?;
                    if !is_missing_on_fixed_drive(&exe, fixed_drives) {
                        return Err(format!(
                            "Entrée ignorée (exécutable de nouveau présent) : {subkey_path}"
                        ));
                    }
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
                            return Err(format!(
                                "Entrée ignorée (dossier d'installation non vide) : {subkey_path}"
                            ));
                        }
                    }
                    Ok(())
                }
                RegistryIssueCategory::AppPathsOrphan => {
                    let default_raw = sub
                        .get_value::<String, _>("")
                        .map_err(|_| format!("Valeur par défaut absente : {subkey_path}"))?;
                    let exe = extract_candidate_local_exe(&default_raw)
                        .ok_or_else(|| format!("App Path non éligible : {subkey_path}"))?;
                    if !is_missing_on_fixed_drive(&exe, fixed_drives) {
                        return Err(format!(
                            "Entrée ignorée (exécutable de nouveau présent) : {subkey_path}"
                        ));
                    }
                    Ok(())
                }
                RegistryIssueCategory::MuiCacheOrphan => Ok(()),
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
            let key = RegKey::predef(hive)
                .open_subkey_with_flags(subkey_path, KEY_READ)
                .map_err(|_| format!("Clé absente : {subkey_path}"))?;
            if key.get_raw_value(value_name).is_err() {
                return Err(format!("Valeur déjà absente : {value_name}"));
            }
            let exe = extract_candidate_local_exe(value_name)
                .ok_or_else(|| format!("Valeur non éligible : {value_name}"))?;
            if !is_missing_on_fixed_drive(&exe, fixed_drives) {
                return Err(format!(
                    "Valeur ignorée (exécutable de nouveau présent) : {value_name}"
                ));
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
fn execute_windows_registry_clean(
    store: &RegistryAuditStore,
    app_data_dir: &Path,
    ids: &[String],
) -> Result<RegistryCleanResult, String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE};

    let fixed_drives = collect_fixed_drive_letters();
    let mut resolved: Vec<StoredRegistryTarget> = Vec::new();
    let mut errors = Vec::new();
    for id in ids {
        let target = store.get(id).ok_or_else(|| {
            format!("Entrée Registre inconnue ({id}). Relancez l'audit avant de nettoyer.")
        })?;
        match revalidate_target_is_still_orphan(&target, &fixed_drives) {
            Ok(()) => resolved.push(target),
            Err(msg) => errors.push(msg),
        }
    }

    if resolved.is_empty() {
        return Err(errors.into_iter().next().unwrap_or_else(|| {
            "Aucune entrée sélectionnée n'est encore orpheline ; nettoyage annulé.".to_string()
        }));
    }

    // 1. Créer la sauvegarde .reg fidèle et complète AVANT toute suppression.
    let mut reg_sections: Vec<String> = Vec::new();
    for target in &resolved {
        match target {
            StoredRegistryTarget::Subkey {
                hklm, subkey_path, ..
            } => {
                let (hive, hive_full) = if *hklm {
                    (HKEY_LOCAL_MACHINE, "HKEY_LOCAL_MACHINE")
                } else {
                    (HKEY_CURRENT_USER, "HKEY_CURRENT_USER")
                };
                export_subkey_to_reg_sections(hive, hive_full, subkey_path, 0, &mut reg_sections)?;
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
                let sec =
                    export_single_value_to_reg_section(hive, hive_full, subkey_path, value_name)?;
                reg_sections.push(sec);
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
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let reg_text = format_reg_file_header(&reg_sections);
    let encoded = encode_utf16le_with_bom(&reg_text);
    let backup_path = write_unique_backup_file(&backups_dir, stamp, &encoded)?;

    // 2. Suppression des clés / valeurs validées.
    let mut removed_count = 0usize;

    for target in &resolved {
        let res = match target {
            StoredRegistryTarget::Subkey {
                hklm, subkey_path, ..
            } => {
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
fn write_section_direct(
    hive: winreg::HKEY,
    section: &ParsedRegSection,
) -> Result<(), std::io::Error> {
    use winreg::{RegKey, RegValue};

    let (key, _) = RegKey::predef(hive).create_subkey(&section.subkey)?;
    for val in &section.values {
        let vtype = u32_to_reg_type(val.vtype)
            .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidData, msg))?;
        let raw = RegValue {
            bytes: std::borrow::Cow::Borrowed(&val.bytes),
            vtype,
        };
        key.set_raw_value(&val.name, &raw)?;
    }
    Ok(())
}

#[cfg(windows)]
fn serialize_validated_sections_to_reg(sections: &[&ParsedRegSection]) -> Result<Vec<u8>, String> {
    let mut blocks = Vec::with_capacity(sections.len());
    for sec in sections {
        let mut lines = vec![format!("[{}\\{}]", sec.hive.full_name(), sec.subkey)];
        for val in &sec.values {
            let vtype = u32_to_reg_type(val.vtype)?;
            let raw = winreg::RegValue {
                bytes: std::borrow::Cow::Borrowed(&val.bytes),
                vtype,
            };
            lines.push(format_reg_value_line(&val.name, &raw)?);
        }
        blocks.push(lines.join("\r\n"));
    }
    Ok(encode_utf16le_with_bom(&format_reg_file_header(&blocks)))
}

#[cfg(windows)]
fn restore_validated_sections_windows(sections: &[ParsedRegSection]) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let mut hklm_for_elevation: Vec<&ParsedRegSection> = Vec::new();

    for sec in sections {
        match sec.hive {
            RegHive::Hkcu => {
                write_section_direct(HKEY_CURRENT_USER, sec).map_err(|e| {
                    format!(
                        "Impossible de restaurer HKEY_CURRENT_USER\\{} : {e}",
                        sec.subkey
                    )
                })?;
            }
            RegHive::Hklm => match write_section_direct(HKEY_LOCAL_MACHINE, sec) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    hklm_for_elevation.push(sec);
                }
                Err(err) => {
                    return Err(format!(
                        "Impossible de restaurer HKEY_LOCAL_MACHINE\\{} : {err}",
                        sec.subkey
                    ));
                }
            },
        }
    }

    if !hklm_for_elevation.is_empty() {
        import_hklm_sections_elevated(&hklm_for_elevation)?;
    }
    Ok(())
}

/// Importe des sections HKLM déjà validées via une copie temporaire créée en exclusif et maintenue
/// ouverte avec `FILE_SHARE_READ` uniquement (aucune écriture/suppression concurrente possible)
/// pendant l'exécution de `regedit.exe` résolu via `actions::windows_dir()`.
#[cfg(windows)]
fn import_hklm_sections_elevated(sections: &[&ParsedRegSection]) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let encoded = serialize_validated_sections_to_reg(sections)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = std::env::temp_dir().join(format!(
        "mokuro-hklm-restore-{}-{nanos}.reg",
        std::process::id()
    ));

    // Création exclusive sans partage en écriture ni suppression : le descripteur reste ouvert
    // pendant toute la durée de l'import `regedit.exe` afin d'empêcher tout remplacement TOCTOU.
    let mut locked_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ)
        .open(&tmp_path)
        .map_err(|e| format!("Impossible de préparer la copie .reg verrouillée : {e}"))?;
    if let Err(e) = locked_file
        .write_all(&encoded)
        .and_then(|()| locked_file.flush())
    {
        drop(locked_file);
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Impossible d'écrire la copie .reg verrouillée : {e}"
        ));
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let regedit = format!("{}\\regedit.exe", crate::actions::windows_dir());
    let verb = to_wide("runas");
    let file = to_wide(&regedit);
    let param = to_wide(&format!("/s \"{}\"", tmp_path.to_string_lossy()));

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = param.as_ptr();
    info.nShow = SW_SHOWNORMAL;

    let ok = unsafe { ShellExecuteExW(&mut info) };
    let result = if ok == 0 {
        Err("Restauration HKLM annulée ou autorisation UAC refusée.".to_string())
    } else if !info.hProcess.is_null() {
        let wait = unsafe { WaitForSingleObject(info.hProcess, 60_000) };
        let mut exit_code: u32 = 1;
        let got = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) };
        unsafe { CloseHandle(info.hProcess) };
        if wait != 0 {
            Err("Délai dépassé lors de la restauration HKLM.".to_string())
        } else if got == 0 || exit_code != 0 {
            Err(format!("regedit.exe a échoué (code {exit_code})."))
        } else {
            Ok(())
        }
    } else {
        Ok(())
    };

    drop(locked_file);
    let _ = fs::remove_file(&tmp_path);
    result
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
        assert!(
            text.starts_with("Windows Registry Editor Version 5.00\r\n; mokuro-backup-v1 sha256=")
        );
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

    #[test]
    fn rejects_modified_or_out_of_scope_reg_backups() {
        // 1. Sauvegarde valide dans le périmètre -> acceptée par le parseur.
        let valid_section = concat!(
            "[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DemoApp]\r\n",
            "\"DisplayName\"=\"Demo\"\r\n",
            "\"Flag\"=dword:00000001\r\n",
            "\"NoneVal\"=hex(0):de,ad,be,ef"
        )
        .to_string();
        let valid_text = format_reg_file_header(&[valid_section]);
        let valid_bytes = encode_utf16le_with_bom(&valid_text);
        let parsed = parse_and_validate_reg_backup(&valid_bytes).expect("valid backup");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].hive, RegHive::Hkcu);
        assert_eq!(parsed[0].values.len(), 3);
        assert_eq!(parsed[0].values[2].vtype, 0);
        assert_eq!(parsed[0].values[2].bytes, vec![0xde, 0xad, 0xbe, 0xef]);

        // 2. Sauvegarde modifiée à la main après création -> refusée (SHA-256 invalide).
        let tampered_text = valid_text.replace("\"Demo\"", "\"Evil\"");
        let tampered_bytes = encode_utf16le_with_bom(&tampered_text);
        assert!(parse_and_validate_reg_backup(&tampered_bytes).is_err());

        // 3. Fichier .reg sans empreinte Mokuro -> refusé.
        let raw_manual = encode_utf16le_with_bom(
            "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DemoApp]\r\n\"DisplayName\"=\"Demo\"\r\n",
        );
        assert!(parse_and_validate_reg_backup(&raw_manual).is_err());

        // 4. Clé hors périmètre (HKLM\...\Run) même avec empreinte valide -> refusée.
        let out_of_scope = format_reg_file_header(&[
            "[HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run]\r\n\"Evil\"=\"C:\\\\evil.exe\""
                .to_string(),
        ]);
        assert!(parse_and_validate_reg_backup(&encode_utf16le_with_bom(&out_of_scope)).is_err());

        // 5. Racine Uninstall elle-même (sans sous-clé) -> refusée.
        let uninstall_root = format_reg_file_header(&[
            "[HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall]\r\n\"X\"=\"Y\""
                .to_string(),
        ]);
        assert!(parse_and_validate_reg_backup(&encode_utf16le_with_bom(&uninstall_root)).is_err());

        // 6. Directive de suppression de clé -> refusée.
        let delete_dir = format_reg_file_header(&[
            "[-HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\DemoApp]"
                .to_string(),
        ]);
        assert!(parse_and_validate_reg_backup(&encode_utf16le_with_bom(&delete_dir)).is_err());
    }

    #[test]
    fn two_backups_in_same_second_create_two_distinct_files() {
        let temp = std::env::temp_dir().join(format!(
            "mokuro-reg-unique-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let backups = registry_backups_dir(&temp);
        let first = write_unique_backup_file(&backups, 1_766_000_000, b"first").unwrap();
        let second = write_unique_backup_file(&backups, 1_766_000_000, b"second").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"second");
        let _ = fs::remove_dir_all(&temp);
    }

    #[cfg(windows)]
    #[test]
    fn roundtrips_six_level_hkcu_key_with_reg_none_and_multiline_string_without_uac() {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, RegType};
        use winreg::{RegKey, RegValue};

        struct RegCleanup(String);
        impl Drop for RegCleanup {
            fn drop(&mut self) {
                let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.0);
            }
        }

        let unique = format!(
            "MokuroTestMOK99_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root_subkey =
            format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{unique}");
        let _cleanup = RegCleanup(root_subkey.clone());

        let (root_key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&root_subkey)
            .expect("create root test key");
        root_key
            .set_value("DisplayName", &"Mokuro Test MOK-99")
            .unwrap();
        root_key
            .set_value(
                "UninstallString",
                &format!("C:\\MokuroNonExistentDir_{unique}\\unins000.exe"),
            )
            .unwrap();

        let multiline = "Première ligne\r\nDeuxième ligne\nTroisième ligne";
        let multiline_bytes = encode_reg_sz_bytes(multiline);
        root_key
            .set_raw_value(
                "Notes",
                &RegValue {
                    bytes: std::borrow::Cow::Borrowed(&multiline_bytes),
                    vtype: RegType::REG_SZ,
                },
            )
            .unwrap();

        let reg_none_bytes = vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x42];
        root_key
            .set_raw_value(
                "RawNone",
                &RegValue {
                    bytes: std::borrow::Cow::Borrowed(&reg_none_bytes),
                    vtype: RegType::REG_NONE,
                },
            )
            .unwrap();

        // 6 niveaux de profondeur sous la clé racine (L1 -> L6).
        let deep_subkey = format!("{root_subkey}\\L1\\L2\\L3\\L4\\L5\\L6");
        let (deep_key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&deep_subkey)
            .expect("create 6-level subkey");
        deep_key
            .set_raw_value(
                "DeepNone",
                &RegValue {
                    bytes: std::borrow::Cow::Borrowed(&[0x01, 0x02, 0x03]),
                    vtype: RegType::REG_NONE,
                },
            )
            .unwrap();
        deep_key
            .set_raw_value(
                "DeepMulti",
                &RegValue {
                    bytes: std::borrow::Cow::Borrowed(&multiline_bytes),
                    vtype: RegType::REG_SZ,
                },
            )
            .unwrap();

        let temp = std::env::temp_dir().join(format!("mokuro-reg-roundtrip-{unique}"));
        let _ = fs::remove_dir_all(&temp);

        let store = RegistryAuditStore::default();
        let mut map = HashMap::new();
        map.insert(
            "test-1".to_string(),
            StoredRegistryTarget::Subkey {
                category: RegistryIssueCategory::UninstallOrphan,
                hklm: false,
                subkey_path: root_subkey.clone(),
            },
        );
        store.replace(map);

        let clean_res =
            clean_registry_entries(&store, &temp, &["test-1".to_string()]).expect("clean hkcu");
        assert_eq!(clean_res.removed_count, 1);
        assert!(clean_res.errors.is_empty(), "{:?}", clean_res.errors);
        // La clé a bien été supprimée.
        assert!(
            RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey_with_flags(&root_subkey, KEY_READ)
                .is_err()
        );

        // Restauration HKCU directe (sans UAC).
        let backup_name = Path::new(&clean_res.backup_path)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        restore_registry_backup(&temp, backup_name).expect("restore hkcu without uac");

        // Vérification à l'octet près des 6 niveaux, REG_NONE et chaîne multi-ligne.
        let restored_root = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(&root_subkey, KEY_READ)
            .expect("restored root");
        let restored_notes = restored_root.get_raw_value("Notes").unwrap();
        assert_eq!(restored_notes.vtype, RegType::REG_SZ);
        assert_eq!(restored_notes.bytes, multiline_bytes);

        let restored_none = restored_root.get_raw_value("RawNone").unwrap();
        assert_eq!(restored_none.vtype, RegType::REG_NONE);
        assert_eq!(restored_none.bytes, reg_none_bytes);

        let restored_deep = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(&deep_subkey, KEY_READ)
            .expect("restored level 6");
        let deep_none = restored_deep.get_raw_value("DeepNone").unwrap();
        assert_eq!(deep_none.vtype, RegType::REG_NONE);
        assert_eq!(deep_none.bytes, vec![0x01, 0x02, 0x03]);
        let deep_multi = restored_deep.get_raw_value("DeepMulti").unwrap();
        assert_eq!(deep_multi.vtype, RegType::REG_SZ);
        assert_eq!(deep_multi.bytes, multiline_bytes);

        let _ = fs::remove_dir_all(&temp);
    }
}
