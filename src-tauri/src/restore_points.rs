//! Gestionnaire de points de restauration système Windows (MOK-78).
//!
//! - **Windows uniquement** (sur macOS, retourne `supported: false`).
//! - Détection de l'état de la Protection du système via le Registre (`SPP\Clients` / `SystemRestore`).
//! - Lecture des points via CIM/WMI (`root\default:SystemRestore`), avec possibilité d'élévation
//!   UAC ponctuelle si l'utilisateur n'est pas administrateur.
//! - Création d'un point via `Checkpoint-Computer` (`-EncodedCommand` UTF-16LE Base64, UAC).
//! - Suppression d'un ancien point via l'API officielle `SrClient.dll::SRRemoveRestorePoint(u32)`
//!   (UAC), avec verrouillage strict du point le plus récent côté backend et frontend.

use std::collections::HashSet;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// Un point de restauration Windows exposé au frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePointEntry {
    pub sequence_number: u32,
    pub description: String,
    pub restore_point_type: String,
    pub created_at: String,
    pub locked: bool,
    pub locked_reason: Option<String>,
}

/// Rapport d'état des points de restauration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePointsReport {
    pub supported: bool,
    pub protection_enabled: bool,
    pub requires_elevation: bool,
    pub entries: Vec<RestorePointEntry>,
    pub message: Option<String>,
}

/// Résultat d'une création ou suppression de point de restauration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePointActionResult {
    pub message: String,
}

/// Garde en mémoire les numéros de séquence connus et le point le plus récent verrouillé.
#[derive(Default)]
pub struct RestorePointStore {
    state: Mutex<RestorePointSnapshot>,
}

#[derive(Default, Clone)]
struct RestorePointSnapshot {
    known_sequences: HashSet<u32>,
    latest_sequence: Option<u32>,
}

impl RestorePointStore {
    fn update(&self, entries: &[RestorePointEntry]) {
        let known_sequences: HashSet<u32> = entries.iter().map(|e| e.sequence_number).collect();
        let latest_sequence = entries.iter().map(|e| e.sequence_number).max();
        if let Ok(mut guard) = self.state.lock() {
            guard.known_sequences = known_sequences;
            guard.latest_sequence = latest_sequence;
        }
    }

    fn check_deletable(&self, sequence_number: u32) -> Result<(), String> {
        let guard = self
            .state
            .lock()
            .map_err(|_| "État interne des points de restauration indisponible.".to_string())?;
        if !guard.known_sequences.contains(&sequence_number) {
            return Err(
                "Point de restauration introuvable dans la liste actuelle. Actualisez la liste."
                    .to_string(),
            );
        }
        if guard.latest_sequence == Some(sequence_number) {
            return Err(
                "Refusé : le point de restauration le plus récent est verrouillé par sécurité."
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Valide et nettoie le libellé d'un point de restauration avant création.
pub fn validate_restore_point_description(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("Point de restauration Mokuro".to_string());
    }
    if trimmed.chars().count() > 120 {
        return Err(
            "Le libellé du point de restauration ne doit pas dépasser 120 caractères.".to_string(),
        );
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Le libellé contient des caractères de contrôle non autorisés.".to_string());
    }
    if trimmed.contains('\'')
        || trimmed.contains('"')
        || trimmed.contains('`')
        || trimmed.contains('$')
    {
        return Err(
            "Le libellé ne doit pas contenir de guillemets, d'apostrophes ou de caractères spéciaux ($ / `)."
                .to_string(),
        );
    }
    Ok(trimmed.to_string())
}

/// Traduit le code `RestorePointType` WMI en libellé français lisible.
pub fn format_restore_point_type(code: u32) -> &'static str {
    match code {
        0 => "Installation d'application",
        1 => "Désinstallation d'application",
        10 => "Installation de pilote",
        12 => "Modification des paramètres",
        13 => "Opération annulée",
        16 => "Mise à jour Windows",
        _ => "Point système",
    }
}

/// Parse une date CIM/WMI (`20261228114500.123456+060`) ou `/Date(ms)/` en `YYYY-MM-DD HH:MM`.
pub fn parse_wmi_datetime(raw: &str) -> String {
    let trimmed = raw.trim();
    // Format `/Date(1735386300000)/` émis par `ConvertTo-Json` sur les DateTime .NET
    if let Some(inner) = trimmed
        .strip_prefix("/Date(")
        .and_then(|s| s.strip_suffix(")/"))
    {
        let digits = inner.split(['+', '-']).next().unwrap_or(inner);
        if let Ok(ms) = digits.parse::<i64>()
            && ms > 0
        {
            return format_unix_secs((ms / 1000) as u64);
        }
    }
    // Format WMI `YYYYMMDDHHMMSS.ffffff+zzz`
    if trimmed.len() >= 14 && trimmed.bytes().take(14).all(|b| b.is_ascii_digit()) {
        let y = &trimmed[0..4];
        let mo = &trimmed[4..6];
        let d = &trimmed[6..8];
        let h = &trimmed[8..10];
        let mi = &trimmed[10..12];
        return format!("{y}-{mo}-{d} {h}:{mi}");
    }
    // ISO-8601 `YYYY-MM-DDTHH:MM:SS...`
    if trimmed.len() >= 16 && trimmed.as_bytes().get(10) == Some(&b'T') {
        return format!("{} {}", &trimmed[0..10], &trimmed[11..16]);
    }
    trimmed.to_string()
}

fn format_unix_secs(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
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
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02} UTC")
}

#[derive(Deserialize)]
struct RawRestorePointJson {
    #[serde(rename = "SequenceNumber")]
    sequence_number: u32,
    #[serde(rename = "Description", default)]
    description: Option<String>,
    #[serde(rename = "RestorePointType", default)]
    restore_point_type: Option<u32>,
    #[serde(rename = "CreationTime", default)]
    creation_time: Option<String>,
}

/// Parse la sortie JSON de `Get-CimInstance SystemRestore | ConvertTo-Json -Compress`,
/// trie du plus récent au plus ancien et verrouille le point le plus récent.
pub fn parse_restore_points_json(raw_json: &str) -> Result<Vec<RestorePointEntry>, String> {
    let trimmed = raw_json.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }

    let raw_list: Vec<RawRestorePointJson> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed)
            .map_err(|e| format!("Format JSON de points de restauration invalide : {e}"))?
    } else {
        let single: RawRestorePointJson = serde_json::from_str(trimmed)
            .map_err(|e| format!("Format JSON de point de restauration invalide : {e}"))?;
        vec![single]
    };

    let mut entries: Vec<RestorePointEntry> = raw_list
        .into_iter()
        .map(|item| RestorePointEntry {
            sequence_number: item.sequence_number,
            description: item
                .description
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| format!("Point #{}", item.sequence_number)),
            restore_point_type: format_restore_point_type(item.restore_point_type.unwrap_or(99))
                .to_string(),
            created_at: item
                .creation_time
                .as_deref()
                .map(parse_wmi_datetime)
                .unwrap_or_else(|| "Date inconnue".to_string()),
            locked: false,
            locked_reason: None,
        })
        .collect();

    entries.sort_by_key(|e| std::cmp::Reverse(e.sequence_number));
    if let Some(latest) = entries.first_mut() {
        latest.locked = true;
        latest.locked_reason = Some(
            "Le point de restauration le plus récent est verrouillé par sécurité.".to_string(),
        );
    }
    Ok(entries)
}

/// Liste les points de restauration Windows. Si `elevate` vaut `true`, lance la lecture avec UAC.
pub fn list_restore_points(
    store: &RestorePointStore,
    elevate: bool,
) -> Result<RestorePointsReport, String> {
    #[cfg(windows)]
    {
        list_windows_restore_points(store, elevate)
    }

    #[cfg(not(windows))]
    {
        let _ = elevate;
        store.update(&[]);
        Ok(RestorePointsReport {
            supported: false,
            protection_enabled: false,
            requires_elevation: false,
            entries: Vec::new(),
            message: Some(
                "Les points de restauration système sont uniquement disponibles sous Windows."
                    .to_string(),
            ),
        })
    }
}

/// Crée un nouveau point de restauration Windows (avec élévation UAC).
pub fn create_restore_point(description: &str) -> Result<RestorePointActionResult, String> {
    let clean_desc = validate_restore_point_description(description)?;

    #[cfg(windows)]
    {
        create_windows_restore_point(&clean_desc)
    }

    #[cfg(not(windows))]
    {
        let _ = clean_desc;
        Err(
            "La création de points de restauration est uniquement disponible sous Windows."
                .to_string(),
        )
    }
}

/// Supprime un ancien point de restauration (jamais le plus récent) via `SRRemoveRestorePoint`.
pub fn delete_restore_point(
    store: &RestorePointStore,
    sequence_number: u32,
) -> Result<RestorePointActionResult, String> {
    store.check_deletable(sequence_number)?;

    #[cfg(windows)]
    {
        delete_windows_restore_point(sequence_number)
    }

    #[cfg(not(windows))]
    {
        Err(
            "La suppression de points de restauration est uniquement disponible sous Windows."
                .to_string(),
        )
    }
}

/// Ouvre l'onglet natif *Protection du système* de Windows (`SystemPropertiesProtection.exe`).
pub fn open_system_protection_settings() -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = format!(
            "{}\\SystemPropertiesProtection.exe",
            crate::actions::system_dir()
        );
        std::process::Command::new(&exe)
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir la Protection du système : {e}"))?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        Err("La Protection du système est uniquement disponible sous Windows.".to_string())
    }
}

// ---------------------------------------------------------------------------
// Implémentation Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn is_system_protection_enabled() -> bool {
    use winreg::RegKey;
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

    let sr_disabled = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore",
            KEY_READ,
        )
        .ok()
        .and_then(|k| k.get_value::<u32, _>("DisableSR").ok())
        .unwrap_or(0);
    if sr_disabled == 1 {
        return false;
    }

    // Vérifie si au moins un volume est enregistré dans SPP\Clients
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SPP\\Clients",
            KEY_READ,
        )
        .ok()
        .and_then(|k| {
            k.get_value::<Vec<String>, _>("{09F7EDC5-294E-4180-AFEF-FBFB8337E9FE}")
                .ok()
        })
        .is_some_and(|vols| !vols.is_empty())
}

#[cfg(windows)]
fn encode_ps_utf16le_base64(script: &str) -> String {
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for unit in script.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    base64_encode(&bytes)
}

#[cfg(windows)]
fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(windows)]
fn powershell_exe_path() -> String {
    format!(
        "{}\\WindowsPowerShell\\v1.0\\powershell.exe",
        crate::actions::system_dir()
    )
}

#[cfg(windows)]
fn run_elevated_powershell(encoded_command: &str, timeout_ms: u32) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let ps = powershell_exe_path();
    let verb = to_wide("runas");
    let file = to_wide(&ps);
    let params = to_wide(&format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {encoded_command}"
    ));

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;

    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        return Err("Autorisation administrateur (UAC) refusée ou annulée.".to_string());
    }

    if !info.hProcess.is_null() {
        let wait = unsafe { WaitForSingleObject(info.hProcess, timeout_ms) };
        let mut exit_code: u32 = 1;
        let got = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) };
        unsafe { CloseHandle(info.hProcess) };
        if wait != 0 {
            return Err(
                "Délai dépassé lors de l'opération sur les points de restauration.".to_string(),
            );
        }
        if got == 0 || exit_code != 0 {
            return Err(format!(
                "L'opération système a échoué (code {exit_code}). Vérifiez que la Protection du système est activée."
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn list_windows_restore_points(
    store: &RestorePointStore,
    elevate: bool,
) -> Result<RestorePointsReport, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let protection_enabled = is_system_protection_enabled();

    if !elevate {
        let script = "Get-CimInstance -Namespace root/default -ClassName SystemRestore -ErrorAction Stop | Select-Object SequenceNumber, Description, RestorePointType, CreationTime | ConvertTo-Json -Compress";
        let encoded = encode_ps_utf16le_base64(script);
        let output = Command::new(powershell_exe_path())
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &encoded,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("Impossible d'interroger les points de restauration : {e}"))?;

        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let entries = parse_restore_points_json(&stdout)?;
            store.update(&entries);
            let message = if !protection_enabled {
                Some(
                    "La Protection du système semble désactivée sur ce PC. Ouvrez les réglages Windows pour l'activer."
                        .to_string(),
                )
            } else {
                None
            };
            return Ok(RestorePointsReport {
                supported: true,
                protection_enabled,
                requires_elevation: false,
                entries,
                message,
            });
        }

        // L'interrogation WMI SystemRestore requiert généralement des droits administrateur.
        return Ok(RestorePointsReport {
            supported: true,
            protection_enabled,
            requires_elevation: true,
            entries: Vec::new(),
            message: Some(if !protection_enabled {
                "La Protection du système semble désactivée. Des droits administrateur sont requis pour lire les points existants."
                    .to_string()
            } else {
                "Windows exige des droits administrateur (UAC) pour lister les points de restauration système."
                    .to_string()
            }),
        });
    }

    // Mode élevé : écrit le JSON dans un fichier temporaire unique puis le supprime aussitôt.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temp_file =
        std::env::temp_dir().join(format!("mokuro-rp-{}-{stamp}.json", std::process::id()));
    let temp_escaped = temp_file.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$items = @(Get-CimInstance -Namespace root/default -ClassName SystemRestore -ErrorAction Stop | Select-Object SequenceNumber, Description, RestorePointType, CreationTime); $json = if ($items.Count -eq 0) {{ '[]' }} else {{ ConvertTo-Json -InputObject $items -Compress }}; [System.IO.File]::WriteAllText('{temp_escaped}', $json, [System.Text.Encoding]::UTF8)"
    );
    let encoded = encode_ps_utf16le_base64(&script);
    let run_res = run_elevated_powershell(&encoded, 30_000);
    let content = std::fs::read_to_string(&temp_file);
    let _ = std::fs::remove_file(&temp_file);

    run_res?;
    let json = content.map_err(|e| format!("Impossible de lire la liste des points : {e}"))?;
    let entries = parse_restore_points_json(&json)?;
    store.update(&entries);

    Ok(RestorePointsReport {
        supported: true,
        protection_enabled,
        requires_elevation: false,
        entries,
        message: if !protection_enabled {
            Some(
                "La Protection du système semble désactivée sur ce PC. Ouvrez les réglages Windows pour l'activer."
                    .to_string(),
            )
        } else {
            None
        },
    })
}

#[cfg(windows)]
fn create_windows_restore_point(description: &str) -> Result<RestorePointActionResult, String> {
    let script = format!(
        "Checkpoint-Computer -Description '{description}' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop"
    );
    let encoded = encode_ps_utf16le_base64(&script);
    run_elevated_powershell(&encoded, 60_000)?;
    Ok(RestorePointActionResult {
        message: format!(
            "Point de restauration « {description} » créé (note : Windows limite par défaut la création automatique à un point toutes les 24 h)."
        ),
    })
}

#[cfg(windows)]
fn delete_windows_restore_point(sequence_number: u32) -> Result<RestorePointActionResult, String> {
    let script = format!(
        "$sig = '[DllImport(\"SrClient.dll\")] public static extern uint SRRemoveRestorePoint(uint dwRPNum);'; $t = Add-Type -MemberDefinition $sig -Name 'SrClientApi' -Namespace 'MokuroWin32' -PassThru; $rc = $t::SRRemoveRestorePoint({sequence_number}); if ($rc -ne 0) {{ exit $rc }}"
    );
    let encoded = encode_ps_utf16le_base64(&script);
    run_elevated_powershell(&encoded, 30_000)?;
    Ok(RestorePointActionResult {
        message: format!("Point de restauration #{sequence_number} supprimé."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_and_multiple_restore_points_and_locks_latest() {
        let json = r#"[
            {"SequenceNumber": 12, "Description": "Avant nettoyage", "RestorePointType": 12, "CreationTime": "20261220103000.000000+060"},
            {"SequenceNumber": 15, "Description": "Windows Update", "RestorePointType": 16, "CreationTime": "/Date(1735386300000)/"}
        ]"#;
        let list = parse_restore_points_json(json).expect("valid json");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].sequence_number, 15);
        assert!(list[0].locked);
        assert_eq!(list[0].restore_point_type, "Mise à jour Windows");
        assert_eq!(list[1].sequence_number, 12);
        assert!(!list[1].locked);
        assert_eq!(list[1].created_at, "2026-12-20 10:30");

        let single = r#"{"SequenceNumber": 7, "Description": "Seul", "RestorePointType": 0, "CreationTime": "2026-12-28T09:15:00Z"}"#;
        let one = parse_restore_points_json(single).expect("single object");
        assert_eq!(one.len(), 1);
        assert!(one[0].locked);
        assert_eq!(one[0].created_at, "2026-12-28 09:15");
    }

    #[test]
    fn validates_restore_point_descriptions_strictly() {
        assert_eq!(
            validate_restore_point_description("  ").unwrap(),
            "Point de restauration Mokuro"
        );
        assert_eq!(
            validate_restore_point_description("Avant nettoyage Mokuro").unwrap(),
            "Avant nettoyage Mokuro"
        );
        assert!(validate_restore_point_description("Bad 'quote").is_err());
        assert!(validate_restore_point_description("Bad $var").is_err());
        assert!(validate_restore_point_description(&"a".repeat(121)).is_err());
    }

    #[test]
    fn store_blocks_deleting_latest_or_unknown_restore_point() {
        let store = RestorePointStore::default();
        let list = parse_restore_points_json(
            r#"[
                {"SequenceNumber": 3, "Description": "Ancien", "RestorePointType": 12, "CreationTime": "20261220103000.000000+060"},
                {"SequenceNumber": 5, "Description": "Récent", "RestorePointType": 12, "CreationTime": "20261228103000.000000+060"}
            ]"#,
        )
        .unwrap();
        store.update(&list);

        assert!(store.check_deletable(999).is_err());
        assert!(store.check_deletable(5).is_err());
        assert!(store.check_deletable(3).is_ok());
    }
}
