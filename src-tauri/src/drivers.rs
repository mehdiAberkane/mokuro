//! Inventaire des pilotes matériels et mises à jour officielles Windows Update (MOK-94).
//!
//! Garde-fous :
//! - Windows uniquement (sur macOS, les pilotes sont intégrés au système).
//! - Sources 100 % officielles : WMI `Win32_PnPSignedDriver` en lecture seule et API COM
//!   `Microsoft.Update.Session` (`Type='Driver'`, pilotes signés WHQL Windows Update).
//! - Aucune source tierce non officielle, aucune commande shell dynamique.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledDriver {
    pub device_name: String,
    pub device_class: String,
    pub manufacturer: String,
    pub driver_version: String,
    pub driver_date: Option<String>,
    pub is_signed: bool,
    pub signer: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverUpdateCandidate {
    pub update_id: String,
    pub title: String,
    pub driver_class: String,
    pub driver_manufacturer: String,
    pub driver_model: String,
    pub driver_ver_date: Option<String>,
    pub is_mandatory: bool,
    pub max_download_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriversInventoryReport {
    pub supported: bool,
    pub drivers: Vec<InstalledDriver>,
    pub total_count: usize,
    pub unsigned_count: usize,
    pub scanned_at_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverUpdatesReport {
    pub supported: bool,
    pub updates: Vec<DriverUpdateCandidate>,
    pub checked_at_ms: u64,
    pub error: Option<String>,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Deserialize)]
struct RawInstalledDriver {
    #[serde(rename = "DeviceName")]
    device_name: Option<String>,
    #[serde(rename = "DeviceClass")]
    device_class: Option<String>,
    #[serde(rename = "Manufacturer")]
    manufacturer: Option<String>,
    #[serde(rename = "DriverVersion")]
    driver_version: Option<String>,
    #[serde(rename = "DriverDate")]
    driver_date: Option<String>,
    #[serde(rename = "IsSigned")]
    is_signed: Option<bool>,
    #[serde(rename = "Signer")]
    signer: Option<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Deserialize)]
struct RawDriverUpdate {
    #[serde(rename = "UpdateId")]
    update_id: Option<String>,
    #[serde(rename = "Title")]
    title: Option<String>,
    #[serde(rename = "DriverClass")]
    driver_class: Option<String>,
    #[serde(rename = "DriverManufacturer")]
    driver_manufacturer: Option<String>,
    #[serde(rename = "DriverModel")]
    driver_model: Option<String>,
    #[serde(rename = "DriverVerDate")]
    driver_ver_date: Option<String>,
    #[serde(rename = "IsMandatory")]
    is_mandatory: Option<bool>,
    #[serde(rename = "MaxDownloadSize")]
    max_download_size: Option<u64>,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn normalize_driver_date(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    // Format ISO `YYYY-MM-DD...`
    if s.len() >= 10
        && s.as_bytes()[4] == b'-'
        && s.as_bytes()[7] == b'-'
        && s[..4].chars().all(|c| c.is_ascii_digit())
    {
        return Some(s[..10].to_string());
    }
    // Format WMI `YYYYMMDD...`
    if s.len() >= 8 && s[..8].chars().all(|c| c.is_ascii_digit()) {
        return Some(format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8]));
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_installed_drivers_json(raw_json: &str) -> Result<Vec<InstalledDriver>, String> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let raw_list: Vec<RawInstalledDriver> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed)
            .map_err(|err| format!("Sortie JSON pilotes invalide : {err}"))?
    } else {
        let single: RawInstalledDriver = serde_json::from_str(trimmed)
            .map_err(|err| format!("Sortie JSON pilote invalide : {err}"))?;
        vec![single]
    };

    let mut seen = std::collections::HashSet::new();
    let mut drivers = Vec::new();
    for item in raw_list {
        let name = item.device_name.unwrap_or_default().trim().to_string();
        if name.is_empty() {
            continue;
        }
        let class = item
            .device_class
            .unwrap_or_else(|| "Autre".to_string())
            .trim()
            .to_string();
        let version = item
            .driver_version
            .unwrap_or_else(|| "—".to_string())
            .trim()
            .to_string();
        let key = format!(
            "{}|{}|{}",
            name.to_ascii_lowercase(),
            class.to_ascii_lowercase(),
            version.to_ascii_lowercase()
        );
        if !seen.insert(key) {
            continue;
        }
        let manufacturer = item
            .manufacturer
            .unwrap_or_else(|| "Inconnu".to_string())
            .trim()
            .to_string();
        let signer = item
            .signer
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let is_signed = item.is_signed.unwrap_or(signer.is_some());
        drivers.push(InstalledDriver {
            device_name: name,
            device_class: if class.is_empty() {
                "Autre".to_string()
            } else {
                class
            },
            manufacturer: if manufacturer.is_empty() {
                "Inconnu".to_string()
            } else {
                manufacturer
            },
            driver_version: if version.is_empty() {
                "—".to_string()
            } else {
                version
            },
            driver_date: normalize_driver_date(item.driver_date.as_deref()),
            is_signed,
            signer,
        });
    }

    drivers.sort_by(|a, b| {
        a.device_class
            .to_ascii_lowercase()
            .cmp(&b.device_class.to_ascii_lowercase())
            .then_with(|| {
                a.device_name
                    .to_ascii_lowercase()
                    .cmp(&b.device_name.to_ascii_lowercase())
            })
    });
    Ok(drivers)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_driver_updates_json(raw_json: &str) -> Result<Vec<DriverUpdateCandidate>, String> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let raw_list: Vec<RawDriverUpdate> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed)
            .map_err(|err| format!("Sortie JSON Windows Update invalide : {err}"))?
    } else {
        let single: RawDriverUpdate = serde_json::from_str(trimmed)
            .map_err(|err| format!("Sortie JSON Windows Update invalide : {err}"))?;
        vec![single]
    };

    let mut updates = Vec::new();
    for item in raw_list {
        let title = item.title.unwrap_or_default().trim().to_string();
        if title.is_empty() {
            continue;
        }
        let update_id = item
            .update_id
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| title.clone());
        updates.push(DriverUpdateCandidate {
            update_id,
            title,
            driver_class: item
                .driver_class
                .unwrap_or_else(|| "Pilote".to_string())
                .trim()
                .to_string(),
            driver_manufacturer: item
                .driver_manufacturer
                .unwrap_or_else(|| "Inconnu".to_string())
                .trim()
                .to_string(),
            driver_model: item.driver_model.unwrap_or_default().trim().to_string(),
            driver_ver_date: normalize_driver_date(item.driver_ver_date.as_deref()),
            is_mandatory: item.is_mandatory.unwrap_or(false),
            max_download_bytes: item.max_download_size.unwrap_or(0),
        });
    }
    Ok(updates)
}

#[cfg(windows)]
fn run_powershell_utf8(script: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let ps = system_root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");

    let wrapped = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $ErrorActionPreference = 'Stop'; {script}"
    );
    let output = Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &wrapped,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| format!("Impossible d'exécuter PowerShell : {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Échec PowerShell (code {:?}).", output.status.code())
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(windows)]
pub fn list_installed_drivers() -> DriversInventoryReport {
    let script = r#"
$items = Get-CimInstance -ClassName Win32_PnPSignedDriver |
  Where-Object { $_.DeviceName } |
  ForEach-Object {
    [PSCustomObject]@{
      DeviceName = $_.DeviceName
      DeviceClass = $_.DeviceClass
      Manufacturer = $_.Manufacturer
      DriverVersion = $_.DriverVersion
      DriverDate = if ($_.DriverDate) { $_.DriverDate.ToString('yyyy-MM-dd') } else { $null }
      IsSigned = $_.IsSigned
      Signer = $_.Signer
    }
  }
$items | ConvertTo-Json -Depth 2 -Compress
"#;

    match run_powershell_utf8(script).and_then(|out| parse_installed_drivers_json(&out)) {
        Ok(drivers) => {
            let total_count = drivers.len();
            let unsigned_count = drivers.iter().filter(|d| !d.is_signed).count();
            DriversInventoryReport {
                supported: true,
                drivers,
                total_count,
                unsigned_count,
                scanned_at_ms: now_epoch_ms(),
                error: None,
            }
        }
        Err(err) => DriversInventoryReport {
            supported: true,
            drivers: Vec::new(),
            total_count: 0,
            unsigned_count: 0,
            scanned_at_ms: now_epoch_ms(),
            error: Some(err),
        },
    }
}

#[cfg(not(windows))]
pub fn list_installed_drivers() -> DriversInventoryReport {
    DriversInventoryReport {
        supported: false,
        drivers: Vec::new(),
        total_count: 0,
        unsigned_count: 0,
        scanned_at_ms: now_epoch_ms(),
        error: None,
    }
}

#[cfg(windows)]
pub fn check_driver_updates() -> DriverUpdatesReport {
    let script = r#"
$session = New-Object -ComObject Microsoft.Update.Session
$searcher = $session.CreateUpdateSearcher()
$result = $searcher.Search("IsInstalled=0 and Type='Driver'")
$list = @()
foreach ($u in $result.Updates) {
  $verDate = $null
  try {
    if ($u.DriverVerDate) { $verDate = ([datetime]$u.DriverVerDate).ToString('yyyy-MM-dd') }
  } catch {}
  $list += [PSCustomObject]@{
    UpdateId = $u.Identity.UpdateID
    Title = $u.Title
    DriverClass = $u.DriverClass
    DriverManufacturer = $u.DriverManufacturer
    DriverModel = $u.DriverModel
    DriverVerDate = $verDate
    IsMandatory = [bool]$u.IsMandatory
    MaxDownloadSize = [uint64]$u.MaxDownloadSize
  }
}
$list | ConvertTo-Json -Depth 2 -Compress
"#;

    match run_powershell_utf8(script).and_then(|out| parse_driver_updates_json(&out)) {
        Ok(updates) => DriverUpdatesReport {
            supported: true,
            updates,
            checked_at_ms: now_epoch_ms(),
            error: None,
        },
        Err(err) => DriverUpdatesReport {
            supported: true,
            updates: Vec::new(),
            checked_at_ms: now_epoch_ms(),
            error: Some(err),
        },
    }
}

#[cfg(not(windows))]
pub fn check_driver_updates() -> DriverUpdatesReport {
    DriverUpdatesReport {
        supported: false,
        updates: Vec::new(),
        checked_at_ms: now_epoch_ms(),
        error: None,
    }
}

#[cfg(windows)]
pub fn open_windows_update_optional() -> Result<(), String> {
    use std::path::PathBuf;
    use std::process::Command;

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let explorer = system_root.join("explorer.exe");
    Command::new(explorer)
        .arg("ms-settings:windowsupdate-optionalupdates")
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Impossible d'ouvrir Windows Update : {err}"))
}

#[cfg(not(windows))]
pub fn open_windows_update_optional() -> Result<(), String> {
    Err("Windows Update n'est disponible que sous Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_installed_drivers_deduplicates_and_normalizes_dates() {
        let json = r#"[
            {"DeviceName":"NVIDIA GeForce RTX","DeviceClass":"Display","Manufacturer":"NVIDIA","DriverVersion":"32.0.15.6603","DriverDate":"2026-10-15","IsSigned":true,"Signer":"Microsoft Windows Hardware Compatibility Publisher"},
            {"DeviceName":"NVIDIA GeForce RTX","DeviceClass":"Display","Manufacturer":"NVIDIA","DriverVersion":"32.0.15.6603","DriverDate":"2026-10-15","IsSigned":true,"Signer":"Microsoft Windows Hardware Compatibility Publisher"},
            {"DeviceName":"Legacy Audio","DeviceClass":"MEDIA","Manufacturer":"Acme","DriverVersion":"1.2.3","DriverDate":"20240105000000.000000+000","IsSigned":false,"Signer":null}
        ]"#;
        let drivers = parse_installed_drivers_json(json).expect("valid json");
        assert_eq!(drivers.len(), 2);
        assert_eq!(drivers[0].device_class, "Display");
        assert_eq!(drivers[0].driver_date.as_deref(), Some("2026-10-15"));
        assert!(drivers[0].is_signed);
        assert_eq!(drivers[1].device_class, "MEDIA");
        assert_eq!(drivers[1].driver_date.as_deref(), Some("2024-01-05"));
        assert!(!drivers[1].is_signed);
    }

    #[test]
    fn parses_single_and_empty_driver_update_payloads() {
        assert!(parse_driver_updates_json("").unwrap().is_empty());
        let single = r#"{"UpdateId":"abc-123","Title":"Intel - Net - 23.60.1.2","DriverClass":"Net","DriverManufacturer":"Intel","DriverModel":"Wi-Fi 6E","DriverVerDate":"2026-09-01","IsMandatory":false,"MaxDownloadSize":12345678}"#;
        let updates = parse_driver_updates_json(single).expect("single update");
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].update_id, "abc-123");
        assert_eq!(updates[0].max_download_bytes, 12_345_678);
    }
}
