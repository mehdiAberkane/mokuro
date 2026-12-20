//! Centre de Mises à jour (`winget`) et vérification des signatures Authenticode (`WinVerifyTrust`)
//! (MOK-20 / Idée F-03).
//!
//! Garanties de sécurité :
//! - zéro appel shell (`cmd`/`powershell`), exécution directe de `winget.exe` (`CREATE_NO_WINDOW`, `current_dir = C:\Windows\System32`) ;
//! - état autoritaire `PackageUpdateStore` par `package_id` + validation stricte d'identifiant `winget` ;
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
use crate::package_manager::PackageManagerKind;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
    /// Faux quand la révocation n'a pas pu être vérifiée (liste hors ligne absente du cache).
    pub revocation_checked: bool,
    /// Signature trouvée dans un catalogue de Windows plutôt que dans le fichier.
    pub via_catalog: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackageUpdate {
    pub name: String,
    pub package_id: String,
    pub current_version: String,
    pub available_version: String,
    pub source: String,
    pub matched_item_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackageUpdatesReport {
    /// Gestionnaire de paquets qui a produit ce rapport.
    pub manager: PackageManagerKind,
    pub manager_available: bool,
    pub updates: Vec<PackageUpdate>,
    /// Nombre de lignes ignorées lors de l'analyse (ex. identifiant tronqué avec `…`).
    pub skipped_count: usize,
    pub checked_at_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackageUpgradeResult {
    pub package_id: String,
    pub success: bool,
    pub message: String,
}

/// État autoritaire côté Rust des mises à jour `winget` découvertes.
#[derive(Default)]
pub struct PackageUpdateStore {
    by_id: RwLock<HashMap<String, PackageUpdate>>,
}

impl PackageUpdateStore {
    pub fn replace_all(&self, updates: &[PackageUpdate]) {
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
            "Signature Authenticode de ce fichier valide et approuvée par Windows.",
        ),
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => (
            SignatureStatus::Unsigned,
            "Aucune signature Authenticode trouvée pour ce fichier, ni dans un catalogue de Windows.",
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

/// Résultat de la vérification Authenticode d'un fichier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSignature {
    pub status: SignatureStatus,
    pub signer: Option<String>,
    pub detail: &'static str,
    /// Vrai seulement si Windows a pu confirmer qu'aucun certificat de la chaîne n'est révoqué.
    pub revocation_checked: bool,
    /// Vrai si la signature vient d'un catalogue de Windows et non du fichier lui-même.
    pub via_catalog: bool,
}

/// Codes `WinVerifyTrust` qui signifient « révocation non vérifiable » (liste hors ligne
/// absente du cache, serveur injoignable), pas « certificat révoqué ».
pub fn is_revocation_unknown(code: i32) -> bool {
    const CRYPT_E_NO_REVOCATION_CHECK: i32 = 0x8009_2012u32 as i32;
    const CRYPT_E_REVOCATION_OFFLINE: i32 = 0x8009_2013u32 as i32;
    const CERT_E_REVOCATION_FAILURE: i32 = 0x800B_010Eu32 as i32;
    matches!(
        code,
        CRYPT_E_NO_REVOCATION_CHECK | CRYPT_E_REVOCATION_OFFLINE | CERT_E_REVOCATION_FAILURE
    )
}

/// Vérifie d'abord avec contrôle de révocation de toute la chaîne. Si Windows ne peut pas
/// conclure sur la révocation, refait la vérification sans ce contrôle et le signale :
/// on n'affiche jamais « valide » en laissant croire que la révocation a été vérifiée.
/// `run(check_revocation)` renvoie le code `WinVerifyTrust` et le signataire.
pub fn verify_with_revocation(
    mut run: impl FnMut(bool) -> (i32, Option<String>),
) -> (i32, Option<String>, bool) {
    let (code, signer) = run(true);
    if is_revocation_unknown(code) {
        let (code, signer) = run(false);
        return (code, signer, false);
    }
    (code, signer, code == 0)
}

/// Nom d'affichage d'un certificat.
#[cfg(windows)]
unsafe fn certificate_display_name(
    cert: *const windows_sys::Win32::Security::Cryptography::CERT_CONTEXT,
) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW,
    };
    if cert.is_null() {
        return None;
    }
    let mut buf = [0u16; 256];
    // SAFETY: `cert` est un contexte de certificat valide fourni par WinTrust.
    let len = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            std::ptr::null(),
            buf.as_mut_ptr(),
            buf.len() as u32,
        )
    };
    if len <= 1 {
        return None;
    }
    let name = String::from_utf16_lossy(&buf[..(len as usize - 1)])
        .trim()
        .to_string();
    (!name.is_empty()).then_some(name)
}

/// Signataire réel lu dans l'état de `WinVerifyTrust` : le certificat feuille de la chaîne du
/// premier signataire, et non le premier certificat du bloc PKCS#7 (souvent une autorité).
#[cfg(windows)]
unsafe fn signer_from_state(state: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    use windows_sys::Win32::Security::WinTrust::{
        WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    };
    if state.is_null() {
        return None;
    }
    // SAFETY: `state` vient de `WinVerifyTrust` (WTD_STATEACTION_VERIFY) et n'est pas encore fermé.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        certificate_display_name((*(*signer).pasCertChain).pCert)
    }
}

/// Catalogue de Windows qui référence un fichier (signature « par catalogue »).
#[cfg(windows)]
struct CatalogMatch {
    admin: isize,
    info: isize,
    catalog: windows_sys::Win32::Security::Cryptography::Catalog::CATALOG_INFO,
    member_tag: Vec<u16>,
    hash: Vec<u8>,
}

#[cfg(windows)]
impl Drop for CatalogMatch {
    fn drop(&mut self) {
        use windows_sys::Win32::Security::Cryptography::Catalog::{
            CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext,
        };
        // SAFETY: handles ouverts par `find_catalog_for_file`, libérés une seule fois.
        unsafe {
            CryptCATAdminReleaseCatalogContext(self.admin, self.info, 0);
            CryptCATAdminReleaseContext(self.admin, 0);
        }
    }
}

#[cfg(windows)]
fn find_catalog_for_file(path: &Path) -> Option<CatalogMatch> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Security::Cryptography::BCRYPT_SHA256_ALGORITHM;
    use windows_sys::Win32::Security::Cryptography::Catalog::{
        CATALOG_INFO, CryptCATAdminAcquireContext2, CryptCATAdminCalcHashFromFileHandle2,
        CryptCATAdminEnumCatalogFromHash, CryptCATAdminReleaseCatalogContext,
        CryptCATAdminReleaseContext, CryptCATCatalogInfoFromContext,
    };

    let file = fs::File::open(path).ok()?;
    let handle = file.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
    let mut admin: isize = 0;
    // SAFETY: pointeurs de sortie valides ; algorithme SHA-256 recommandé pour les catalogues récents.
    let acquired = unsafe {
        CryptCATAdminAcquireContext2(
            &mut admin,
            std::ptr::null(),
            BCRYPT_SHA256_ALGORITHM,
            std::ptr::null(),
            0,
        )
    };
    if acquired == 0 {
        return None;
    }
    let release_admin = |admin: isize| unsafe {
        CryptCATAdminReleaseContext(admin, 0);
    };

    let mut len: u32 = 0;
    // SAFETY: premier appel pour connaître la taille de l'empreinte.
    unsafe {
        CryptCATAdminCalcHashFromFileHandle2(admin, handle, &mut len, std::ptr::null_mut(), 0);
    }
    if len == 0 || len > 128 {
        release_admin(admin);
        return None;
    }
    let mut hash = vec![0u8; len as usize];
    // SAFETY: `hash` a la taille annoncée par l'appel précédent.
    if unsafe {
        CryptCATAdminCalcHashFromFileHandle2(admin, handle, &mut len, hash.as_mut_ptr(), 0)
    } == 0
    {
        release_admin(admin);
        return None;
    }
    hash.truncate(len as usize);

    // SAFETY: empreinte valide ; aucun catalogue précédent.
    let info = unsafe {
        CryptCATAdminEnumCatalogFromHash(admin, hash.as_ptr(), len, 0, std::ptr::null_mut())
    };
    if info == 0 {
        release_admin(admin);
        return None;
    }
    // SAFETY: structure C initialisée à zéro, taille renseignée.
    let mut catalog: CATALOG_INFO = unsafe { std::mem::zeroed() };
    catalog.cbStruct = std::mem::size_of::<CATALOG_INFO>() as u32;
    if unsafe { CryptCATCatalogInfoFromContext(info, &mut catalog, 0) } == 0 {
        unsafe {
            CryptCATAdminReleaseCatalogContext(admin, info, 0);
        }
        release_admin(admin);
        return None;
    }

    let member_tag: Vec<u16> = hash
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<String>()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    Some(CatalogMatch {
        admin,
        info,
        catalog,
        member_tag,
        hash,
    })
}

/// Un appel complet à `WinVerifyTrust` (vérification, lecture du signataire, fermeture).
#[cfg(windows)]
fn run_win_verify_trust(
    wide_path: &[u16],
    catalog: Option<&mut CatalogMatch>,
    check_revocation: bool,
    online: bool,
) -> (i32, Option<String>) {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_CATALOG_INFO, WINTRUST_DATA, WINTRUST_DATA_0,
        WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_CATALOG, WTD_CHOICE_FILE,
        WTD_REVOKE_NONE, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE, WinVerifyTrust,
    };

    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide_path.as_ptr(),
        hFile: null_mut(),
        pgKnownSubject: null_mut(),
    };
    // SAFETY: structure C initialisée à zéro puis remplie.
    let mut catalog_info: WINTRUST_CATALOG_INFO = unsafe { zeroed() };
    // SAFETY: idem.
    let mut trust_data: WINTRUST_DATA = unsafe { zeroed() };
    trust_data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    trust_data.dwUIChoice = WTD_UI_NONE;
    trust_data.fdwRevocationChecks = if check_revocation {
        WTD_REVOKE_WHOLECHAIN
    } else {
        WTD_REVOKE_NONE
    };
    // Par défaut, aucune requête réseau : seules les listes de révocation déjà en cache.
    trust_data.dwProvFlags = if online {
        0
    } else {
        WTD_CACHE_ONLY_URL_RETRIEVAL
    };
    match catalog {
        Some(found) => {
            catalog_info.cbStruct = size_of::<WINTRUST_CATALOG_INFO>() as u32;
            catalog_info.pcwszCatalogFilePath = found.catalog.wszCatalogFile.as_ptr();
            catalog_info.pcwszMemberTag = found.member_tag.as_ptr();
            catalog_info.pcwszMemberFilePath = wide_path.as_ptr();
            catalog_info.pbCalculatedFileHash = found.hash.as_mut_ptr();
            catalog_info.cbCalculatedFileHash = found.hash.len() as u32;
            catalog_info.hCatAdmin = found.admin;
            trust_data.dwUnionChoice = WTD_CHOICE_CATALOG;
            trust_data.Anonymous = WINTRUST_DATA_0 {
                pCatalog: &mut catalog_info,
            };
        }
        None => {
            trust_data.dwUnionChoice = WTD_CHOICE_FILE;
            trust_data.Anonymous = WINTRUST_DATA_0 {
                pFile: &mut file_info,
            };
        }
    }
    trust_data.dwStateAction = WTD_STATEACTION_VERIFY;

    let mut action_guid = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: toutes les structures pointées vivent jusqu'à la fermeture de l'état.
    let code = unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action_guid,
            (&mut trust_data as *mut WINTRUST_DATA).cast(),
        )
    };
    // SAFETY: l'état n'est pas encore fermé.
    let signer = unsafe { signer_from_state(trust_data.hWVTStateData) };

    // Libérer impérativement `hWVTStateData`.
    trust_data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action_guid,
            (&mut trust_data as *mut WINTRUST_DATA).cast(),
        );
    }
    (code, signer)
}

/// Vérifie la signature Authenticode d'un fichier : signature incorporée, sinon catalogue de
/// Windows ; révocation de toute la chaîne contrôlée (cache seulement, sauf `online`).
#[cfg(windows)]
pub fn verify_file_authenticode(path: &Path, online: bool) -> FileSignature {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let (mut code, mut signer, mut revocation_checked) =
        verify_with_revocation(|revoke| run_win_verify_trust(&wide, None, revoke, online));
    let mut via_catalog = false;
    if classify_winverifytrust_code(code).0 == SignatureStatus::Unsigned
        && let Some(mut found) = find_catalog_for_file(path)
    {
        (code, signer, revocation_checked) = verify_with_revocation(|revoke| {
            run_win_verify_trust(&wide, Some(&mut found), revoke, online)
        });
        via_catalog = true;
    }

    let (status, detail) = classify_winverifytrust_code(code);
    FileSignature {
        status,
        signer: if status == SignatureStatus::Unsigned {
            None
        } else {
            signer
        },
        detail,
        revocation_checked: status == SignatureStatus::Valid && revocation_checked,
        via_catalog: via_catalog && status != SignatureStatus::Unsigned,
    }
}

/// Vérifie la signature Authenticode Win32 (`WinVerifyTrust`) du binaire principal d'un `InstalledItem`.
#[cfg(windows)]
pub fn verify_item_authenticode(item: &InstalledItem, online: bool) -> AuthenticodeInfo {
    let Some(bin_path) = resolve_primary_binary_path(item) else {
        return AuthenticodeInfo {
            item_id: item.id.clone(),
            binary_path: None,
            status: SignatureStatus::Unavailable,
            signer: None,
            detail: "Aucun exécutable principal (.exe) identifiable pour vérifier la signature."
                .to_string(),
            revocation_checked: false,
            via_catalog: false,
        };
    };

    let signature = verify_file_authenticode(&bin_path, online);
    AuthenticodeInfo {
        item_id: item.id.clone(),
        binary_path: Some(bin_path.to_string_lossy().to_string()),
        status: signature.status,
        signer: signature.signer,
        detail: signature.detail.to_string(),
        revocation_checked: signature.revocation_checked,
        via_catalog: signature.via_catalog,
    }
}

#[cfg(not(windows))]
pub fn verify_item_authenticode(item: &InstalledItem, _online: bool) -> AuthenticodeInfo {
    AuthenticodeInfo {
        item_id: item.id.clone(),
        binary_path: None,
        status: SignatureStatus::Unavailable,
        signer: None,
        detail: "Vérification Authenticode disponible uniquement sous Windows.".to_string(),
        revocation_checked: false,
        via_catalog: false,
    }
}

/// Résout le chemin absolu de `winget.exe` uniquement dans `%LOCALAPPDATA%\Microsoft\WindowsApps`
/// sans jamais recourir au `PATH` ni au dossier courant (MOK-34).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn resolve_winget_binary() -> Option<PathBuf> {
    let local = env::var("LOCALAPPDATA").ok()?;
    let candidate = PathBuf::from(local)
        .join("Microsoft")
        .join("WindowsApps")
        .join("winget.exe");
    candidate.is_file().then_some(candidate)
}

#[cfg(windows)]
pub(crate) enum TimedCommandOutcome {
    Finished {
        success: bool,
        stdout: String,
        stderr: String,
    },
    TimedOut,
    Cancelled,
}

/// Exécute une commande Windows avec lecture asynchrone de stdout/stderr, délai maximum
/// et drapeau d'annulation (tue le processus en cas d'annulation ou de timeout, MOK-34).
#[cfg(windows)]
pub(crate) fn run_command_with_timeout(
    cmd: &mut std::process::Command,
    timeout: std::time::Duration,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<TimedCommandOutcome, std::io::Error> {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;

    let stdout_handle = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let started = Instant::now();
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(TimedCommandOutcome::Cancelled);
        }
        if let Some(exit) = child.try_wait()? {
            break exit;
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(TimedCommandOutcome::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(100));
    };

    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    Ok(TimedCommandOutcome::Finished {
        success: status.success(),
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
    })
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
) -> Vec<PackageUpdate> {
    parse_winget_upgrade_output_with_skipped(stdout, installed_items).0
}

/// Variante retournant aussi le nombre de lignes tronquées (`…`) ignorées lors de l'analyse (MOK-34).
pub fn parse_winget_upgrade_output_with_skipped(
    stdout: &str,
    installed_items: &[InstalledItem],
) -> (Vec<PackageUpdate>, usize) {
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
        return (Vec::new(), 0);
    };

    let has_source_column = sep_idx
        .checked_sub(1)
        .and_then(|idx| lines.get(idx))
        .is_some_and(|header| header.to_ascii_lowercase().contains("source"));

    let mut updates = Vec::new();
    let mut skipped_count = 0usize;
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
            if package_id.contains('…') || package_id.contains("...") {
                skipped_count += 1;
            }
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

        updates.push(PackageUpdate {
            name,
            package_id,
            current_version,
            available_version,
            source,
            matched_item_id,
        });
    }

    (updates, skipped_count)
}

/// Construit les arguments de `winget upgrade` : `--accept-package-agreements` n'est passé
/// que si l'utilisateur a explicitement accepté les conditions de l'éditeur (MOK-34).
pub fn build_winget_upgrade_args(package_id: &str, accept_agreements: bool) -> Vec<String> {
    let mut args = vec![
        "upgrade".to_string(),
        "--id".to_string(),
        package_id.to_string(),
        "--exact".to_string(),
        "--accept-source-agreements".to_string(),
        "--disable-interactivity".to_string(),
    ];
    if accept_agreements {
        args.push("--accept-package-agreements".to_string());
    }
    args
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
pub fn run_winget_updates_check(installed_items: &[InstalledItem]) -> PackageUpdatesReport {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    let checked_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);

    let Some(winget_bin) = resolve_winget_binary() else {
        return PackageUpdatesReport {
            manager: PackageManagerKind::Winget,
            manager_available: false,
            updates: Vec::new(),
            skipped_count: 0,
            checked_at_ms,
            error: Some(
                "winget introuvable dans %LOCALAPPDATA%\\Microsoft\\WindowsApps.".to_string(),
            ),
        };
    };

    let mut cmd = Command::new(&winget_bin);
    cmd.args([
        "upgrade",
        "--accept-source-agreements",
        "--disable-interactivity",
    ])
    .current_dir(crate::actions::system_dir())
    .creation_flags(CREATE_NO_WINDOW);

    let cancel = AtomicBool::new(false);
    match run_command_with_timeout(&mut cmd, Duration::from_secs(90), &cancel) {
        Ok(TimedCommandOutcome::Finished { stdout, .. }) => {
            let (updates, skipped_count) =
                parse_winget_upgrade_output_with_skipped(&stdout, installed_items);
            PackageUpdatesReport {
                manager: PackageManagerKind::Winget,
                manager_available: true,
                updates,
                skipped_count,
                checked_at_ms,
                error: None,
            }
        }
        Ok(TimedCommandOutcome::TimedOut) => PackageUpdatesReport {
            manager: PackageManagerKind::Winget,
            manager_available: true,
            updates: Vec::new(),
            skipped_count: 0,
            checked_at_ms,
            error: Some(
                "La vérification winget a dépassé le délai maximal (90 s) et a été interrompue."
                    .to_string(),
            ),
        },
        Ok(TimedCommandOutcome::Cancelled) => PackageUpdatesReport {
            manager: PackageManagerKind::Winget,
            manager_available: true,
            updates: Vec::new(),
            skipped_count: 0,
            checked_at_ms,
            error: Some("Vérification winget annulée.".to_string()),
        },
        Err(err) => PackageUpdatesReport {
            manager: PackageManagerKind::Winget,
            manager_available: false,
            updates: Vec::new(),
            skipped_count: 0,
            checked_at_ms,
            error: Some(format!(
                "winget introuvable ou inaccessible sur cette machine ({err})."
            )),
        },
    }
}

#[cfg(not(windows))]
pub fn run_winget_updates_check(_installed_items: &[InstalledItem]) -> PackageUpdatesReport {
    PackageUpdatesReport {
        manager: PackageManagerKind::Winget,
        manager_available: false,
        updates: Vec::new(),
        skipped_count: 0,
        checked_at_ms: 0,
        error: Some("winget est uniquement disponible sous Windows.".to_string()),
    }
}

/// Met à jour un paquet `winget` validé à la demande avec délai maximal, annulation et
/// consentement explicite pour les accords de licence (MOK-34).
#[cfg(windows)]
pub fn run_winget_package_upgrade_with_options(
    package_id: &str,
    accept_agreements: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<PackageUpgradeResult, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::time::Duration;

    if !is_valid_winget_id(package_id) {
        return Err(format!("Identifiant winget refusé : {package_id}"));
    }

    let winget_bin = resolve_winget_binary().ok_or_else(|| {
        "winget introuvable dans %LOCALAPPDATA%\\Microsoft\\WindowsApps.".to_string()
    })?;

    let args = build_winget_upgrade_args(package_id, accept_agreements);
    let mut cmd = Command::new(&winget_bin);
    cmd.args(&args)
        .current_dir(crate::actions::system_dir())
        .creation_flags(CREATE_NO_WINDOW);

    match run_command_with_timeout(&mut cmd, Duration::from_secs(600), cancel)
        .map_err(|e| format!("Impossible d'exécuter winget : {e}"))?
    {
        TimedCommandOutcome::Cancelled => Ok(PackageUpgradeResult {
            package_id: package_id.to_string(),
            success: false,
            message: "Mise à jour annulée par l'utilisateur.".to_string(),
        }),
        TimedCommandOutcome::TimedOut => Ok(PackageUpgradeResult {
            package_id: package_id.to_string(),
            success: false,
            message: "La mise à jour a dépassé le délai maximal (10 min) et a été interrompue."
                .to_string(),
        }),
        TimedCommandOutcome::Finished { success: true, .. } => Ok(PackageUpgradeResult {
            package_id: package_id.to_string(),
            success: true,
            message: format!("{package_id} a été mis à jour avec succès."),
        }),
        TimedCommandOutcome::Finished {
            success: false,
            stdout,
            stderr,
        } => {
            let stderr = stderr.trim().to_string();
            let stdout = stdout.trim().to_string();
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
            Ok(PackageUpgradeResult {
                package_id: package_id.to_string(),
                success: false,
                message: detail,
            })
        }
    }
}

#[cfg(not(windows))]
pub fn run_winget_package_upgrade_with_options(
    _package_id: &str,
    _accept_agreements: bool,
    _cancel: &std::sync::atomic::AtomicBool,
) -> Result<PackageUpgradeResult, String> {
    Err("La mise à jour winget est uniquement prise en charge sous Windows.".to_string())
}

/// Compatibilité pour les appels simples sans options explicites.
pub fn run_winget_package_upgrade(package_id: &str) -> Result<PackageUpgradeResult, String> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    run_winget_package_upgrade_with_options(package_id, false, &cancel)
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

        // `--accept-package-agreements` uniquement sur accord explicite (MOK-34)
        let without_consent = build_winget_upgrade_args("7zip.7zip", false);
        assert!(
            !without_consent
                .iter()
                .any(|a| a == "--accept-package-agreements")
        );
        let with_consent = build_winget_upgrade_args("7zip.7zip", true);
        assert!(
            with_consent
                .iter()
                .any(|a| a == "--accept-package-agreements")
        );

        // Lignes avec identifiant tronqué `…` comptabilisées dans `skipped_count`
        let truncated_table = "\
Nom               ID                          Version  Disponible  Source\n\
-------------------------------------------------------------------------\n\
7-Zip             7zip.7zip                   24.08    24.09       winget\n\
Very Long App     Microsoft.VeryLongIdTru…    1.0.0    2.0.0       winget\n";
        let (parsed, skipped) = parse_winget_upgrade_output_with_skipped(truncated_table, &[]);
        assert_eq!(parsed.len(), 1);
        assert_eq!(skipped, 1);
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

    #[test]
    fn valid_only_claims_revocation_checked_when_windows_could_check_it() {
        const OFFLINE: i32 = 0x8009_2013u32 as i32;
        const REVOKED: i32 = 0x800B_010Cu32 as i32;
        const NO_SIGNATURE: i32 = 0x800B_0100u32 as i32;

        // Chaîne vérifiée, révocation comprise.
        let mut calls = Vec::new();
        let result = verify_with_revocation(|revoke| {
            calls.push(revoke);
            (0, Some("Éditeur".to_string()))
        });
        assert_eq!(result, (0, Some("Éditeur".to_string()), true));
        assert_eq!(calls, vec![true]);

        // Liste de révocation absente du cache : seconde vérification sans révocation, signalée.
        let mut calls = Vec::new();
        let result = verify_with_revocation(|revoke| {
            calls.push(revoke);
            if revoke {
                (OFFLINE, None)
            } else {
                (0, Some("Éditeur".to_string()))
            }
        });
        assert_eq!(result, (0, Some("Éditeur".to_string()), false));
        assert_eq!(calls, vec![true, false]);

        // Certificat révoqué : jamais « valide », pas de seconde tentative.
        let result = verify_with_revocation(|_| (REVOKED, None));
        assert_eq!(
            classify_winverifytrust_code(result.0).0,
            SignatureStatus::Invalid
        );
        assert!(!result.2);

        let result = verify_with_revocation(|_| (NO_SIGNATURE, None));
        assert_eq!(
            classify_winverifytrust_code(result.0).0,
            SignatureStatus::Unsigned
        );
        assert!(is_revocation_unknown(0x800B_010Eu32 as i32));
        assert!(!is_revocation_unknown(REVOKED));
    }

    /// Fixtures réelles de Windows : `kernel32.dll` (signé par Microsoft, par catalogue sur les
    /// versions récentes) et un fichier non signé créé pour le test.
    #[test]
    #[cfg(windows)]
    fn verifies_catalog_signed_system_files_and_unsigned_files() {
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let kernel = Path::new(&system).join("System32").join("kernel32.dll");
        let signed = verify_file_authenticode(&kernel, false);
        assert_eq!(signed.status, SignatureStatus::Valid, "{signed:?}");
        assert!(
            signed
                .signer
                .as_deref()
                .is_some_and(|s| s.contains("Microsoft")),
            "{signed:?}"
        );

        let unsigned_path =
            std::env::temp_dir().join(format!("mokuro_unsigned_{}.exe", std::process::id()));
        fs::write(&unsigned_path, b"MZ not a real executable").unwrap();
        let unsigned = verify_file_authenticode(&unsigned_path, false);
        let _ = fs::remove_file(&unsigned_path);
        assert_ne!(unsigned.status, SignatureStatus::Valid, "{unsigned:?}");
        assert!(unsigned.signer.is_none() && !unsigned.revocation_checked);
    }
}
