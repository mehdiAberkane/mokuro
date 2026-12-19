//! Centre de Mises à jour (`winget`) et vérification des signatures Authenticode (`WinVerifyTrust`)
//! (MOK-20 / Idée F-03).
//!
//! Garanties de sécurité :
//! - zéro appel shell (`cmd`/`powershell`), exécution directe de `winget.exe` (`CREATE_NO_WINDOW`, `current_dir = C:\Windows\System32`) ;
//! - état autoritaire `WingetUpdateStore` par `package_id` + validation stricte d'identifiant `winget` ;
//! - vérification Authenticode Win32 native (`WinVerifyTrust` avec `WTD_UI_NONE` + extraction du signataire)
//!   uniquement sur fichiers locaux réels filtrés par `fs_guard`.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
#[cfg(windows)]
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::fs_guard::{is_safe_scannable_dir, should_skip_entry_metadata};
use crate::icons::parse_display_icon_spec;
use crate::models::InstalledItem;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const SYSTEM32_DIR: &str = "C:\\Windows\\System32";

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    Valid,
    Unsigned,
    Invalid,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticodeInfo {
    pub item_id: String,
    pub binary_path: Option<String>,
    pub status: SignatureStatus,
    pub signer: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WingetPackageUpdate {
    pub name: String,
    pub package_id: String,
    pub current_version: String,
    pub available_version: String,
    pub source: String,
    pub matched_item_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WingetUpdatesReport {
    pub winget_available: bool,
    pub updates: Vec<WingetPackageUpdate>,
    pub checked_at_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WingetUpgradeResult {
    pub package_id: String,
    pub success: bool,
    pub message: String,
}

/// État autoritaire côté Rust des mises à jour `winget` découvertes.
#[derive(Default)]
pub struct WingetUpdateStore {
    by_id: RwLock<HashMap<String, WingetPackageUpdate>>,
}

impl WingetUpdateStore {
    pub fn replace_all(&self, updates: &[WingetPackageUpdate]) {
        if let Ok(mut map) = self.by_id.write() {
            map.clear();
            for u in updates {
                map.insert(u.package_id.clone(), u.clone());
            }
        }
    }

    pub fn contains(&self, package_id: &str) -> bool {
        self.by_id
            .read()
            .ok()
            .is_some_and(|map| map.contains_key(package_id))
    }

    pub fn remove(&self, package_id: &str) {
        if let Ok(mut map) = self.by_id.write() {
            map.remove(package_id);
        }
    }
}

/// Valide strictement un identifiant de paquet `winget` (ex. `7zip.7zip`, `Microsoft.VisualStudioCode`).
pub fn is_valid_winget_id(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.len() < 2 || trimmed.len() > 128 || trimmed.starts_with('-') {
        return false;
    }
    trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

/// Classe un code de retour `WinVerifyTrust` en `(SignatureStatus, detail)`.
pub fn classify_winverifytrust_code(code: i32) -> (SignatureStatus, &'static str) {
    const ERROR_SUCCESS: i32 = 0;
    const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100u32 as i32;
    const TRUST_E_SUBJECT_FORM_UNKNOWN: i32 = 0x800B_0003u32 as i32;
    const TRUST_E_PROVIDER_UNKNOWN: i32 = 0x800B_0001u32 as i32;
    const TRUST_E_EXPLICIT_DISTRUST: i32 = 0x800B_0111u32 as i32;
    const TRUST_E_BAD_DIGEST: i32 = 0x8009_6010u32 as i32;
    const CERT_E_EXPIRED: i32 = 0x800B_0101u32 as i32;
    const CERT_E_UNTRUSTEDROOT: i32 = 0x800B_0109u32 as i32;
    const CERT_E_REVOKED: i32 = 0x800B_010Cu32 as i32;

    match code {
        ERROR_SUCCESS => (
            SignatureStatus::Valid,
            "Signature Authenticode valide et approuvée par Windows.",
        ),
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => (
            SignatureStatus::Unsigned,
            "Aucune signature numérique Authenticode trouvée sur cet exécutable.",
        ),
        CERT_E_EXPIRED => (
            SignatureStatus::Invalid,
            "Le certificat de signature numérique a expiré.",
        ),
        CERT_E_REVOKED => (
            SignatureStatus::Invalid,
            "Le certificat de signature numérique a été révoqué.",
        ),
        CERT_E_UNTRUSTEDROOT => (
            SignatureStatus::Invalid,
            "Signé par une autorité racine non approuvée par Windows.",
        ),
        TRUST_E_EXPLICIT_DISTRUST => (
            SignatureStatus::Invalid,
            "Certificat explicitement marqué comme non fiable.",
        ),
        TRUST_E_BAD_DIGEST => (
            SignatureStatus::Invalid,
            "Empreinte numérique invalide (binaire modifié ou corrompu).",
        ),
        _ => (
            SignatureStatus::Invalid,
            "La vérification de la signature numérique Authenticode a échoué.",
        ),
    }
}

fn is_ignored_helper_exe(stem_lower: &str) -> bool {
    stem_lower.starts_with("unins")
        || stem_lower.contains("uninstall")
        || stem_lower.starts_with("setup")
        || stem_lower.starts_with("crash")
        || stem_lower.starts_with("update")
        || stem_lower.starts_with("vc_redist")
}

/// Résout le binaire principal `.exe` d'un `InstalledItem` pour vérification Authenticode.
#[cfg_attr(not(windows), allow(dead_code))]
fn resolve_primary_binary_path(item: &InstalledItem) -> Option<PathBuf> {
    if let Some(raw_icon) = item.display_icon.as_deref()
        && let Some((path_str, _)) = parse_display_icon_spec(raw_icon)
        && path_str.to_ascii_lowercase().ends_with(".exe")
    {
        let p = PathBuf::from(&path_str);
        if let Ok(meta) = fs::symlink_metadata(&p)
            && meta.is_file()
            && !should_skip_entry_metadata(&meta)
        {
            return Some(p);
        }
    }

    if let Some(loc) = item.install_location.as_deref()
        && is_safe_scannable_dir(loc)
        && let Ok(entries) = fs::read_dir(loc)
    {
        let target_lower = item.name.to_ascii_lowercase();
        let mut best: Option<(u8, u64, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            let is_exe = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
            if !is_exe {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || should_skip_entry_metadata(&meta) {
                continue;
            }
            let stem_lower = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if is_ignored_helper_exe(&stem_lower) {
                continue;
            }
            let prio = if !stem_lower.is_empty()
                && (target_lower.contains(&stem_lower) || stem_lower.contains(&target_lower))
            {
                0
            } else {
                1
            };
            let size = meta.len();
            let replace = match &best {
                None => true,
                Some((bp, bs, _)) => prio < *bp || (prio == *bp && size > *bs),
            };
            if replace {
                best = Some((prio, size, path));
            }
        }
        return best.map(|(_, _, p)| p);
    }

    None
}

/// Extrait le nom d'affichage du signataire Authenticode embarqué (si présent) via CryptoAPI.
#[cfg(windows)]
fn extract_authenticode_signer(wide_path: &[u16]) -> Option<String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Security::Cryptography::{
        CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
        CERT_QUERY_FORMAT_FLAG_BINARY, CERT_QUERY_OBJECT_FILE, CertCloseStore,
        CertEnumCertificatesInStore, CertFreeCertificateContext, CertGetNameStringW, CryptMsgClose,
        CryptQueryObject, HCERTSTORE, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
    };

    let mut encoding: u32 = 0;
    let mut content_type: u32 = 0;
    let mut format_type: u32 = 0;
    let mut cert_store: HCERTSTORE = null_mut();
    let mut crypt_msg: *mut std::ffi::c_void = null_mut();

    // SAFETY: `wide_path` est terminé par NUL ; tous les pointeurs de sortie sont valides.
    let ok = unsafe {
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wide_path.as_ptr().cast(),
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            &mut encoding,
            &mut content_type,
            &mut format_type,
            &mut cert_store,
            &mut crypt_msg,
            null_mut(),
        )
    };

    if ok == 0 {
        return None;
    }

    let mut signer_name: Option<String> = None;
    if !cert_store.is_null() {
        // SAFETY: `cert_store` est un handle valide ouvert par `CryptQueryObject`.
        let cert_ctx = unsafe { CertEnumCertificatesInStore(cert_store, null()) };
        if !cert_ctx.is_null() {
            let mut buf = [0u16; 256];
            // SAFETY: `cert_ctx` est un contexte de certificat valide.
            let len = unsafe {
                CertGetNameStringW(
                    cert_ctx,
                    CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    0,
                    null_mut(),
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            };
            if len > 1 {
                let slice = &buf[..(len as usize - 1)];
                let s = String::from_utf16_lossy(slice).trim().to_string();
                if !s.is_empty() {
                    signer_name = Some(s);
                }
            }
            unsafe {
                CertFreeCertificateContext(cert_ctx);
            }
        }
        unsafe {
            CertCloseStore(cert_store, 0);
        }
    }

    if !crypt_msg.is_null() {
        // SAFETY: `crypt_msg` est un handle valide ouvert par `CryptQueryObject`.
        unsafe {
            CryptMsgClose(crypt_msg);
        }
    }

    let _ = (X509_ASN_ENCODING, PKCS_7_ASN_ENCODING);
    signer_name
}

/// Vérifie la signature Authenticode Win32 (`WinVerifyTrust`) du binaire principal d'un `InstalledItem`.
#[cfg(windows)]
pub fn verify_item_authenticode(item: &InstalledItem) -> AuthenticodeInfo {
    let Some(bin_path) = resolve_primary_binary_path(item) else {
        return AuthenticodeInfo {
            item_id: item.id.clone(),
            binary_path: None,
            status: SignatureStatus::Unavailable,
            signer: None,
            detail: "Aucun exécutable principal (.exe) identifiable pour vérifier la signature."
                .to_string(),
        };
    };

    let bin_str = bin_path.to_string_lossy().to_string();
    let (status, signer, detail) = verify_file_authenticode(&bin_path);
    AuthenticodeInfo {
        item_id: item.id.clone(),
        binary_path: Some(bin_str),
        status,
        signer,
        detail: detail.to_string(),
    }
}

/// Vérifie la signature Authenticode d'un fichier : statut, signataire et explication.
#[cfg(windows)]
pub fn verify_file_authenticode(path: &Path) -> (SignatureStatus, Option<String>, &'static str) {
    use std::ffi::OsStr;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE, WinVerifyTrust,
    };

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: null_mut(),
        pgKnownSubject: null_mut(),
    };

    let mut trust_data: WINTRUST_DATA = unsafe { zeroed() };
    trust_data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    trust_data.pPolicyCallbackData = null_mut();
    trust_data.pSIPClientData = null_mut();
    trust_data.dwUIChoice = WTD_UI_NONE;
    trust_data.fdwRevocationChecks = WTD_REVOKE_NONE;
    trust_data.dwUnionChoice = WTD_CHOICE_FILE;
    trust_data.Anonymous = WINTRUST_DATA_0 {
        pFile: &mut file_info,
    };
    trust_data.dwStateAction = WTD_STATEACTION_VERIFY;
    trust_data.hWVTStateData = null_mut();
    trust_data.pwszURLReference = null_mut();

    let mut action_guid = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `trust_data`, `file_info` et `wide` sont valides pour la durée de l'appel.
    let status_code = unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action_guid,
            (&mut trust_data as *mut WINTRUST_DATA).cast(),
        )
    };

    // Libérer impérativement `hWVTStateData`
    trust_data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action_guid,
            (&mut trust_data as *mut WINTRUST_DATA).cast(),
        );
    }

    let (status, detail) = classify_winverifytrust_code(status_code);
    let signer = if status != SignatureStatus::Unsigned {
        extract_authenticode_signer(&wide)
    } else {
        None
    };

    (status, signer, detail)
}

#[cfg(not(windows))]
pub fn verify_item_authenticode(item: &InstalledItem) -> AuthenticodeInfo {
    AuthenticodeInfo {
        item_id: item.id.clone(),
        binary_path: None,
        status: SignatureStatus::Unavailable,
        signer: None,
        detail: "Vérification Authenticode disponible uniquement sous Windows.".to_string(),
    }
}

/// Résout le chemin de `winget.exe` sans passer par aucun shell.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn resolve_winget_binary() -> PathBuf {
    if let Ok(local) = env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local)
            .join("Microsoft")
            .join("WindowsApps")
            .join("winget.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("winget.exe")
}

/// Normalise un nom de logiciel ou un segment d'identifiant `winget` en conservant les préfixes
/// alphanumériques liés par un tiret (ex. `"7-Zip 24.08 (x64 edition)"` -> `"7zip"`).
pub(crate) fn normalize_package_key(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for word in raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | ',')) {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Ignorer les numéros de version (ex. "24.08", "1.95.0", "2024")
        if trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'v' || b == b'V')
        {
            continue;
        }
        let alnum: String = trimmed
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if alnum.is_empty()
            || matches!(
                alnum.as_str(),
                "x64" | "x86" | "64bit" | "32bit" | "bit" | "edition" | "user" | "installer"
            )
        {
            continue;
        }
        cleaned.push_str(&alnum);
    }
    cleaned
}

/// Parse la sortie tabulaire de `winget upgrade` (français ou anglais) et croise avec l'inventaire.
pub fn parse_winget_upgrade_output(
    stdout: &str,
    installed_items: &[InstalledItem],
) -> Vec<WingetPackageUpdate> {
    let mut exact_map: HashMap<String, String> = HashMap::new();
    let mut item_keys: Vec<(String, String)> = Vec::new();
    for item in installed_items {
        let key = normalize_package_key(&item.name);
        if key.len() >= 3 {
            exact_map
                .entry(key.clone())
                .or_insert_with(|| item.id.clone());
            item_keys.push((key, item.id.clone()));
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

    let lines: Vec<&str> = stdout.lines().collect();
    // Trouver la ligne de séparation `------...` suivant l'en-tête
    let sep_idx = lines.iter().position(|line| {
        let trimmed = line.trim();
        trimmed.len() >= 20 && trimmed.bytes().all(|b| b == b'-')
    });

    let Some(sep_idx) = sep_idx else {
        return Vec::new();
    };

    let has_source_column = sep_idx
        .checked_sub(1)
        .and_then(|idx| lines.get(idx))
        .is_some_and(|header| header.to_ascii_lowercase().contains("source"));

    let mut updates = Vec::new();
    for raw_line in &lines[sep_idx + 1..] {
        // Ignorer les lignes de progression contenant \r ou les résumés en bas de tableau
        let clean_line = raw_line.rsplit('\r').next().unwrap_or(raw_line).trim();
        if clean_line.is_empty()
            || clean_line.starts_with('-')
            || clean_line.contains("mises à niveau")
            || clean_line.contains("upgrades available")
            || clean_line.contains("upgrade available")
            || clean_line.contains("package(s) have version numbers")
            || clean_line.contains("numéros de version ne pouvant pas être déterminés")
            || clean_line.contains("following packages")
            || clean_line.contains("paquets suivants")
        {
            continue;
        }

        // Découpage robuste par tokens depuis la droite : gère les noms avec espaces,
        // l'UTF-8, les IDs longs séparés par un seul espace et les versions préfixées par `<` / `>`.
        let tokens = tokenize_winget_row(clean_line);
        let (name, package_id, current_version, available_version, source) =
            if has_source_column && tokens.len() >= 5 {
                let n = tokens.len();
                (
                    tokens[..n - 4].join(" "),
                    tokens[n - 4].clone(),
                    tokens[n - 3].clone(),
                    tokens[n - 2].clone(),
                    tokens[n - 1].clone(),
                )
            } else if !has_source_column && tokens.len() >= 4 {
                let n = tokens.len();
                (
                    tokens[..n - 3].join(" "),
                    tokens[n - 3].clone(),
                    tokens[n - 2].clone(),
                    tokens[n - 1].clone(),
                    "winget".to_string(),
                )
            } else {
                continue;
            };

        if name.is_empty()
            || !is_valid_winget_id(&package_id)
            || available_version.is_empty()
            || !available_version.bytes().any(|b| b.is_ascii_digit())
            || current_version.eq_ignore_ascii_case(&available_version)
        {
            continue;
        }

        // Correspondance avec l'inventaire Mokuro (nom exact, dernier segment d'ID, dossier ou préfixe >= 4 car.)
        let name_key = normalize_package_key(&name);
        let id_tail_key = package_id
            .rsplit('.')
            .next()
            .map(normalize_package_key)
            .unwrap_or_default();
        let matched_item_id = exact_map
            .get(&name_key)
            .or_else(|| exact_map.get(&id_tail_key))
            .cloned()
            .or_else(|| {
                item_keys
                    .iter()
                    .find(|(ik, _)| {
                        (name_key.len() >= 4
                            && (ik.starts_with(&name_key) || name_key.starts_with(ik.as_str())))
                            || (id_tail_key.len() >= 4 && ik.starts_with(&id_tail_key))
                    })
                    .map(|(_, id)| id.clone())
            });

        updates.push(WingetPackageUpdate {
            name,
            package_id,
            current_version,
            available_version,
            source,
            matched_item_id,
        });
    }

    updates
}

/// Découpe une ligne `winget upgrade` en tokens whitespace tout en fusionnant les préfixes `<` / `>`
/// avec la version suivante (ex. `< 2.45.0` reste un seul token de version).
fn tokenize_winget_row(line: &str) -> Vec<String> {
    let raw: Vec<&str> = line.split_whitespace().collect();
    let mut tokens = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if (raw[i] == "<" || raw[i] == ">") && i + 1 < raw.len() {
            tokens.push(format!("{} {}", raw[i], raw[i + 1]));
            i += 2;
        } else {
            tokens.push(raw[i].to_string());
            i += 1;
        }
    }
    tokens
}

/// Exécute `winget upgrade` en lecture seule (sans shell, sans fenêtre console) et croise les résultats.
#[cfg(windows)]
pub fn run_winget_updates_check(installed_items: &[InstalledItem]) -> WingetUpdatesReport {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let checked_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);

    let winget_bin = resolve_winget_binary();
    let output = Command::new(&winget_bin)
        .args([
            "upgrade",
            "--accept-source-agreements",
            "--disable-interactivity",
        ])
        .current_dir(SYSTEM32_DIR)
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let updates = parse_winget_upgrade_output(&stdout, installed_items);
            WingetUpdatesReport {
                winget_available: true,
                updates,
                checked_at_ms,
                error: None,
            }
        }
        Err(err) => WingetUpdatesReport {
            winget_available: false,
            updates: Vec::new(),
            checked_at_ms,
            error: Some(format!(
                "winget introuvable ou inaccessible sur cette machine ({err})."
            )),
        },
    }
}

#[cfg(not(windows))]
pub fn run_winget_updates_check(_installed_items: &[InstalledItem]) -> WingetUpdatesReport {
    WingetUpdatesReport {
        winget_available: false,
        updates: Vec::new(),
        checked_at_ms: 0,
        error: Some("winget est uniquement disponible sous Windows.".to_string()),
    }
}

/// Met à jour un paquet `winget` validé à la demande (sans shell, ID validé contre `WingetUpdateStore`).
#[cfg(windows)]
pub fn run_winget_package_upgrade(package_id: &str) -> Result<WingetUpgradeResult, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    if !is_valid_winget_id(package_id) {
        return Err(format!("Identifiant winget refusé : {package_id}"));
    }

    let winget_bin = resolve_winget_binary();
    let output = Command::new(&winget_bin)
        .args([
            "upgrade",
            "--id",
            package_id,
            "--exact",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity",
        ])
        .current_dir(SYSTEM32_DIR)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Impossible d'exécuter winget : {e}"))?;

    if output.status.success() {
        Ok(WingetUpgradeResult {
            package_id: package_id.to_string(),
            success: true,
            message: format!("{package_id} a été mis à jour avec succès."),
        })
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else {
            stdout
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Échec de la mise à jour winget.")
                .to_string()
        };
        Ok(WingetUpgradeResult {
            package_id: package_id.to_string(),
            success: false,
            message: detail,
        })
    }
}

#[cfg(not(windows))]
pub fn run_winget_package_upgrade(_package_id: &str) -> Result<WingetUpgradeResult, String> {
    Err("La mise à jour winget est uniquement prise en charge sous Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource, StartupImpact};

    #[test]
    fn validates_winget_package_ids_strictly() {
        assert!(is_valid_winget_id("7zip.7zip"));
        assert!(is_valid_winget_id("Microsoft.VisualStudioCode"));
        assert!(is_valid_winget_id("Notepad++.Notepad++"));
        assert!(!is_valid_winget_id(""));
        assert!(!is_valid_winget_id("--force"));
        assert!(!is_valid_winget_id("foo; calc.exe"));
        assert!(!is_valid_winget_id("foo bar"));
        assert!(!is_valid_winget_id("a&b"));
    }

    #[test]
    fn classifies_winverifytrust_status_codes() {
        assert_eq!(classify_winverifytrust_code(0).0, SignatureStatus::Valid);
        assert_eq!(
            classify_winverifytrust_code(0x800B_0100u32 as i32).0,
            SignatureStatus::Unsigned
        );
        assert_eq!(
            classify_winverifytrust_code(0x800B_0101u32 as i32).0,
            SignatureStatus::Invalid
        );
        assert_eq!(
            classify_winverifytrust_code(0x8009_6010u32 as i32).0,
            SignatureStatus::Invalid
        );
    }

    #[test]
    fn parses_winget_upgrade_tables_in_french_and_english_and_matches_inventory() {
        let sample_fr = r#"
Nom                      ID                         Version   Disponible  Source
--------------------------------------------------------------------------------
7-Zip 24.08 (x64)        7zip.7zip                  24.08     24.09       winget
Visual Studio Code       Microsoft.VisualStudioCode 1.95.0    1.96.2      winget
2 mises à niveau disponibles.
"#;

        let installed = vec![InstalledItem {
            id: "reg:hklm64:7-Zip".to_string(),
            name: "7-Zip 24.08 (x64 edition)".to_string(),
            kind: ItemKind::Program,
            source: ItemSource::RegistryHklm64,
            publisher: Some("Igor Pavlov".to_string()),
            version: Some("24.08".to_string()),
            install_location: Some("C:\\Program Files\\7-Zip".to_string()),
            drive: Some("C:".to_string()),
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: StartupImpact::None,
            startup_entries: Vec::new(),
        }];

        let updates = parse_winget_upgrade_output(sample_fr, &installed);
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].package_id, "7zip.7zip");
        assert_eq!(updates[0].current_version, "24.08");
        assert_eq!(updates[0].available_version, "24.09");
        assert_eq!(
            updates[0].matched_item_id.as_deref(),
            Some("reg:hklm64:7-Zip")
        );
        assert_eq!(updates[1].package_id, "Microsoft.VisualStudioCode");
        assert_eq!(updates[1].name, "Visual Studio Code");
        assert_eq!(updates[1].current_version, "1.95.0");
        assert_eq!(updates[1].available_version, "1.96.2");

        let sample_en = r#"
Name                     Id                         Version   Available   Source
--------------------------------------------------------------------------------
Git                      Git.Git                    < 2.45.0  2.47.1      winget
1 upgrades available.
"#;
        let updates_en = parse_winget_upgrade_output(sample_en, &installed);
        assert_eq!(updates_en.len(), 1);
        assert_eq!(updates_en[0].package_id, "Git.Git");
        assert_eq!(updates_en[0].current_version, "< 2.45.0");
        assert_eq!(updates_en[0].available_version, "2.47.1");
    }
}
