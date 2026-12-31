//! Détection de l'impact au démarrage Windows (MOK-22 / Idée F-05).
//!
//! Lecture croisée 100 % native en lecture seule (zéro shell, zéro PowerShell) :
//! - Clés Registre `HKCU/HKLM\...\Run` et `WOW6432Node\...\Run` ;
//! - État réel activé/désactivé depuis `Explorer\StartupApproved\Run`, `Run32` et `StartupFolder` ;
//! - Dossiers `Shell:Startup` (utilisateur & global) ;
//! - Tâches planifiées XML (`C:\Windows\System32\Tasks`, hors tâches système `Microsoft\Windows`)
//!   possédant un déclencheur `<LogonTrigger>` ou `<BootTrigger>`.

#[cfg(windows)]
use std::collections::HashMap;
use std::collections::HashSet;
use std::env;
#[cfg(windows)]
use std::fs;
#[cfg(windows)]
use std::path::PathBuf;

use crate::footprint::normalize_match_key;
use crate::fs_guard::is_safe_scannable_dir;
#[cfg(windows)]
use crate::fs_guard::should_skip_entry_metadata;
use crate::icons::parse_display_icon_spec;
use crate::models::{
    InstalledItem, StartupEntry, StartupImpact, clean_opt_string, decode_xml_entities,
    normalize_path,
};

/// Entrée brute de démarrage collectée avant croisement avec l'inventaire.
#[derive(Debug, Clone)]
pub struct RawStartupSignal {
    pub name: String,
    pub source: &'static str,
    pub command: String,
    pub executable_path: Option<String>,
    pub enabled: bool,
    /// Lancé à la demande ou à heure fixe, pas à l'ouverture de session (macOS).
    pub on_demand: bool,
    /// Identifiants d'applications déclarés par l'agent, en minuscules (macOS).
    pub bundle_ids: Vec<String>,
}

/// Détermine si une valeur binaire `Explorer\StartupApproved\*` correspond à un état activé.
/// Sous Windows 8/10/11, l'octet 0 pair (ex. `0x02`, `0x06`) = activé ; impair (ex. `0x03`, `0x01`) = désactivé.
pub fn is_startup_approved_enabled(bytes: &[u8]) -> bool {
    match bytes.first() {
        Some(&first) => (first & 1) == 0,
        None => true,
    }
}

/// Développe les variables d'environnement courantes dans une commande de démarrage.
fn expand_env_vars_in_cmd(raw: &str) -> String {
    let vars = [
        ("%SystemRoot%", "SystemRoot"),
        ("%WINDIR%", "WINDIR"),
        ("%ProgramFiles%", "ProgramFiles"),
        ("%ProgramFiles(x86)%", "ProgramFiles(x86)"),
        ("%LOCALAPPDATA%", "LOCALAPPDATA"),
        ("%APPDATA%", "APPDATA"),
        ("%USERPROFILE%", "USERPROFILE"),
        ("%PROGRAMDATA%", "PROGRAMDATA"),
    ];

    let mut out = raw.to_string();
    for (token, key) in vars {
        let lower = out.to_ascii_lowercase();
        let token_lower = token.to_ascii_lowercase();
        if let Some(pos) = lower.find(&token_lower)
            && let Ok(val) = env::var(key)
        {
            let mut replaced = String::with_capacity(out.len() + val.len());
            replaced.push_str(&out[..pos]);
            replaced.push_str(val.trim_end_matches('\\'));
            replaced.push_str(&out[pos + token.len()..]);
            out = replaced;
        }
    }
    out
}

/// Extrait le chemin d'exécutable normalisé depuis une ligne de commande Windows `Run` / tâche planifiée.
pub fn extract_command_executable(raw_cmd: &str) -> Option<String> {
    let expanded = expand_env_vars_in_cmd(raw_cmd);
    let trimmed = expanded.trim();
    if trimmed.is_empty() {
        return None;
    }

    let candidate = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let mut end = None;
        for ext in [".exe", ".com", ".bat", ".cmd", ".vbs"] {
            if let Some(idx) = lower.find(ext) {
                end = Some(idx + ext.len());
                break;
            }
        }
        match end {
            Some(pos) => &trimmed[..pos],
            None => trimmed.split_whitespace().next().unwrap_or(trimmed),
        }
    };

    let norm = normalize_path(candidate)?;
    let bytes = norm.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(norm)
    } else {
        None
    }
}

/// Décode un fichier XML de tâche planifiée Windows (UTF-16LE avec/sans BOM ou UTF-8).
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_task_xml_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_be_bytes([p[0], p[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    // Heuristique UTF-16LE sans BOM (présence de NUL sur les octets impairs)
    if bytes.len() >= 8 && bytes[1] == 0 && bytes[3] == 0 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    String::from_utf8(bytes.to_vec()).ok()
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let rest = &xml[start..];
    let end = rest.find(&close)?;
    let decoded = decode_xml_entities(&rest[..end]);
    clean_opt_string(Some(&decoded))
}

fn extract_xml_section_ci<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let lower = xml.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let open_pos = lower.find(&open)?;
    let after_open = &lower[open_pos..];
    let gt = after_open.find('>')?;
    let content_start = open_pos + gt + 1;
    let end_rel = lower[content_start..].find(&close)?;
    Some(&xml[content_start..content_start + end_rel])
}

fn has_enabled_startup_trigger(xml: &str) -> Option<bool> {
    let lower = xml.to_ascii_lowercase();
    let mut found_any = false;
    for tag in ["logontrigger", "boottrigger"] {
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        let mut cursor = 0;
        while let Some(rel) = lower[cursor..].find(&open) {
            let start = cursor + rel;
            found_any = true;
            if let Some(end_rel) = lower[start..].find(&close) {
                let block = &lower[start..start + end_rel];
                if !block.contains("<enabled>false</enabled>") {
                    return Some(true);
                }
                cursor = start + end_rel + close.len();
            } else {
                // Balise auto-fermante `<LogonTrigger />` : activée par défaut
                return Some(true);
            }
        }
    }
    found_any.then_some(false)
}

/// Parse le XML d'une tâche planifiée Windows et retourne un `RawStartupSignal`
/// uniquement si elle dispose d'un déclencheur `<LogonTrigger` ou `<BootTrigger`.
pub fn parse_scheduled_task_xml(task_name: &str, xml: &str) -> Option<RawStartupSignal> {
    let trigger_enabled = has_enabled_startup_trigger(xml)?;

    let command_raw = extract_xml_tag(xml, "Command")?;
    let args_raw = extract_xml_tag(xml, "Arguments");
    let full_cmd = match args_raw {
        Some(args) => format!("{command_raw} {args}"),
        None => command_raw.clone(),
    };

    // Lire `<Enabled>` au niveau `<Settings>` (et pas sur un trigger annexe désactivé, MOK-36).
    let settings_enabled = extract_xml_section_ci(xml, "settings")
        .map(|s| !s.to_ascii_lowercase().contains("<enabled>false</enabled>"))
        .unwrap_or(true);
    let enabled = settings_enabled && trigger_enabled;
    let executable_path = extract_command_executable(&command_raw);

    Some(RawStartupSignal {
        name: task_name.to_string(),
        source: "scheduled_task",
        command: full_cmd,
        executable_path,
        enabled,
        on_demand: false,
        bundle_ids: Vec::new(),
    })
}

/// Extrait de manière heuristique et sans COM un chemin cible `.exe` depuis un raccourci `.lnk`.
#[cfg_attr(not(windows), allow(dead_code))]
fn extract_exe_path_from_lnk_bytes(bytes: &[u8]) -> Option<String> {
    // 1. Recherche de chaînes UTF-16LE contenant `:\` et `.exe`
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    let mut current = String::new();
    for &u in &units {
        if (0x20..=0x7E).contains(&u) {
            current.push(u as u8 as char);
        } else {
            if let Some(found) = find_windows_exe_in_text(&current) {
                return Some(found);
            }
            current.clear();
        }
    }
    if let Some(found) = find_windows_exe_in_text(&current) {
        return Some(found);
    }

    // 2. Fallback ASCII (LocalBasePath dans ShellLinkInfo)
    let mut ascii_buf = String::new();
    for &b in bytes {
        if (0x20..=0x7E).contains(&b) {
            ascii_buf.push(b as char);
        } else {
            if let Some(found) = find_windows_exe_in_text(&ascii_buf) {
                return Some(found);
            }
            ascii_buf.clear();
        }
    }
    find_windows_exe_in_text(&ascii_buf)
}

fn find_windows_exe_in_text(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let exe_pos = lower.find(".exe")?;
    let prefix = &text[..exe_pos + 4];
    let colon_pos = prefix.rfind(":\\")?;
    if colon_pos == 0 {
        return None;
    }
    let drive_idx = colon_pos - 1;
    if !prefix.as_bytes()[drive_idx].is_ascii_alphabetic() {
        return None;
    }
    normalize_path(&prefix[drive_idx..])
}

#[cfg(windows)]
fn read_approved_map(root: winreg::HKEY, subkey: &str) -> HashMap<String, bool> {
    use winreg::RegKey;
    use winreg::enums::KEY_READ;

    let mut map = HashMap::new();
    let Ok(key) = RegKey::predef(root).open_subkey_with_flags(subkey, KEY_READ) else {
        return map;
    };
    for (name, val) in key.enum_values().flatten() {
        map.insert(
            name.to_ascii_lowercase(),
            is_startup_approved_enabled(&val.bytes),
        );
    }
    map
}

#[cfg(windows)]
fn collect_registry_run_signals(signals: &mut Vec<RawStartupSignal>) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let sources = [
        (
            HKEY_CURRENT_USER,
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
            "registry_run_hkcu",
        ),
        (
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
            "registry_run_hklm",
        ),
        (
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32",
            "registry_run_hklm",
        ),
    ];

    for (hive, run_path, approved_path, source_tag) in sources {
        let approved = read_approved_map(hive, approved_path);
        let Ok(run_key) = RegKey::predef(hive).open_subkey_with_flags(run_path, KEY_READ) else {
            continue;
        };

        for (val_name, _) in run_key.enum_values().flatten() {
            let Ok(cmd) = run_key.get_value::<String, _>(&val_name) else {
                continue;
            };
            let Some(cleaned_cmd) = clean_opt_string(Some(&cmd)) else {
                continue;
            };
            let enabled = approved
                .get(&val_name.to_ascii_lowercase())
                .copied()
                .unwrap_or(true);
            let executable_path = extract_command_executable(&cleaned_cmd);

            signals.push(RawStartupSignal {
                name: val_name,
                source: source_tag,
                command: cleaned_cmd,
                executable_path,
                enabled,
                on_demand: false,
                bundle_ids: Vec::new(),
            });
        }
    }
}

#[cfg(windows)]
fn collect_startup_folder_signals(signals: &mut Vec<RawStartupSignal>) {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let mut folders: Vec<(PathBuf, HashMap<String, bool>)> = Vec::new();
    if let Ok(appdata) = env::var("APPDATA") {
        let user_startup = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        let approved = read_approved_map(
            HKEY_CURRENT_USER,
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
        );
        folders.push((user_startup, approved));
    }

    let program_data = env::var("PROGRAMDATA").unwrap_or_else(|_| "C:\\ProgramData".to_string());
    let common_startup = PathBuf::from(program_data)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("StartUp");
    let approved_common = read_approved_map(
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
    );
    folders.push((common_startup, approved_common));

    for (dir, approved) in folders {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file()
                || meta.len() == 0
                || meta.len() > 256 * 1024
                || should_skip_entry_metadata(&meta)
            {
                continue;
            }
            let Some(file_name) = entry.file_name().to_str().map(ToString::to_string) else {
                continue;
            };
            let lower = file_name.to_ascii_lowercase();
            if lower == "desktop.ini" {
                continue;
            }

            let enabled = approved.get(&lower).copied().unwrap_or(true);
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&file_name)
                .to_string();

            let executable_path = if lower.ends_with(".lnk") {
                fs::read(&path)
                    .ok()
                    .and_then(|b| extract_exe_path_from_lnk_bytes(&b))
            } else if lower.ends_with(".exe") {
                path.to_str().and_then(normalize_path)
            } else {
                None
            };

            let command = executable_path
                .clone()
                .unwrap_or_else(|| path.to_string_lossy().to_string());

            signals.push(RawStartupSignal {
                name: stem,
                source: "startup_folder",
                command,
                executable_path,
                enabled,
                on_demand: false,
                bundle_ids: Vec::new(),
            });
        }
    }
}

#[cfg(windows)]
fn collect_scheduled_tasks_signals(signals: &mut Vec<RawStartupSignal>) {
    let tasks_root = PathBuf::from(format!("{}\\Tasks", crate::actions::system_dir()));
    if !tasks_root.is_dir() {
        return;
    }

    let mut stack: Vec<(PathBuf, usize)> = vec![(tasks_root, 0)];
    let mut visited = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        if depth > 3 || visited > 400 {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 400 {
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if should_skip_entry_metadata(&meta) {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
                continue;
            };

            if meta.is_dir() {
                // Ignorer les tâches internes Microsoft\Windows pour rester rapide et pertinent
                if depth == 0 && name.eq_ignore_ascii_case("microsoft") {
                    continue;
                }
                stack.push((path, depth + 1));
            } else if meta.is_file()
                && meta.len() > 0
                && meta.len() <= 256 * 1024
                && let Ok(bytes) = fs::read(&path)
                && let Some(xml) = decode_task_xml_bytes(&bytes)
                && let Some(sig) = parse_scheduled_task_xml(&name, &xml)
            {
                signals.push(sig);
            }
        }
    }
}

/// Collecte tous les signaux de démarrage Windows locaux en lecture seule.
#[cfg(windows)]
pub fn collect_local_startup_signals() -> Vec<RawStartupSignal> {
    let mut signals = Vec::new();
    collect_registry_run_signals(&mut signals);
    collect_startup_folder_signals(&mut signals);
    collect_scheduled_tasks_signals(&mut signals);
    signals
}

#[cfg(target_os = "macos")]
pub fn collect_local_startup_signals() -> Vec<RawStartupSignal> {
    crate::mac_startup::collect_signals()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn collect_local_startup_signals() -> Vec<RawStartupSignal> {
    Vec::new()
}

/// Croise la liste des signaux de démarrage Windows avec l'inventaire des programmes/jeux
/// pour renseigner `startup_impact` et `startup_entries` sur chaque `InstalledItem`.
pub fn enrich_items_with_startup(items: &mut [InstalledItem], signals: &[RawStartupSignal]) {
    if signals.is_empty() {
        return;
    }

    for item in items.iter_mut() {
        let item_name_key = normalize_match_key(&item.name);
        let safe_dir_prefix = item
            .install_location
            .as_deref()
            .filter(|loc| is_safe_scannable_dir(loc))
            .map(|loc| format!("{}\\", loc.trim_end_matches('\\').to_ascii_lowercase()));

        let icon_exe_lower = item
            .display_icon
            .as_deref()
            .and_then(parse_display_icon_spec)
            .map(|(p, _)| p.to_ascii_lowercase());

        let mut matched: Vec<StartupEntry> = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();

        for sig in signals {
            let sig_exe_lower = sig.executable_path.as_deref().map(str::to_ascii_lowercase);

            let matches_icon = icon_exe_lower
                .as_deref()
                .zip(sig_exe_lower.as_deref())
                .is_some_and(|(a, b)| a == b);

            let matches_dir = safe_dir_prefix
                .as_deref()
                .zip(sig_exe_lower.as_deref())
                .is_some_and(|(prefix, exe)| exe.starts_with(prefix));

            let sig_name_key = normalize_match_key(&sig.name);
            let matches_name = item_name_key.len() >= 4
                && sig_name_key.len() >= 4
                && item_name_key == sig_name_key;

            if matches_icon || matches_dir || matches_name {
                let dedup = format!("{}:{}", sig.source, sig.name.to_ascii_lowercase());
                if seen_keys.insert(dedup) {
                    matched.push(StartupEntry {
                        name: sig.name.clone(),
                        source: sig.source.to_string(),
                        command: sig.command.clone(),
                        enabled: sig.enabled,
                        on_demand: sig.on_demand,
                        shared: false,
                    });
                }
            }
        }

        if !matched.is_empty() {
            let has_active = matched.iter().any(|e| e.enabled);
            item.startup_impact = if has_active {
                StartupImpact::Active
            } else {
                StartupImpact::Disabled
            };
            item.startup_entries = matched;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};

    #[test]
    fn decodes_startup_approved_enabled_and_disabled_flags() {
        // 0x02 = activé, 0x03 = désactivé dans le Gestionnaire des tâches Windows
        assert!(is_startup_approved_enabled(&[
            0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        assert!(!is_startup_approved_enabled(&[
            0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        assert!(is_startup_approved_enabled(&[]));
    }

    #[test]
    fn parses_scheduled_task_xml_logon_and_boot_triggers() {
        let logon_task = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task>
  <Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
  <Settings><Enabled>true</Enabled></Settings>
  <Actions>
    <Exec>
      <Command>"C:\Program Files\AcmeSync\AcmeSync.exe"</Command>
      <Arguments>--minimized</Arguments>
    </Exec>
  </Actions>
</Task>"#;

        let parsed = parse_scheduled_task_xml("AcmeSyncAutoStart", logon_task)
            .expect("logon task should be detected");
        assert!(parsed.enabled);
        assert_eq!(
            parsed.executable_path.as_deref(),
            Some("C:\\Program Files\\AcmeSync\\AcmeSync.exe")
        );

        let disabled_task = r#"<Task>
  <Triggers><BootTrigger /></Triggers>
  <Settings><Enabled>false</Enabled></Settings>
  <Actions><Exec><Command>C:\Tools\Updater.exe</Command></Exec></Actions>
</Task>"#;
        let parsed_disabled =
            parse_scheduled_task_xml("DisabledUpdater", disabled_task).expect("boot task");
        assert!(!parsed_disabled.enabled);

        let periodic_only = r#"<Task>
  <Triggers><CalendarTrigger /></Triggers>
  <Actions><Exec><Command>C:\Tools\Daily.exe</Command></Exec></Actions>
</Task>"#;
        assert!(parse_scheduled_task_xml("DailyOnly", periodic_only).is_none());
    }

    #[test]
    fn extracts_command_executable_and_matches_installed_items() {
        assert_eq!(
            extract_command_executable("\"C:\\Program Files (x86)\\Steam\\steam.exe\" -silent")
                .as_deref(),
            Some("C:\\Program Files (x86)\\Steam\\steam.exe")
        );

        let signals = vec![
            RawStartupSignal {
                name: "Steam".to_string(),
                source: "registry_run_hkcu",
                command: "\"C:\\Program Files (x86)\\Steam\\steam.exe\" -silent".to_string(),
                executable_path: Some("C:\\Program Files (x86)\\Steam\\steam.exe".to_string()),
                enabled: true,
                on_demand: false,
                bundle_ids: Vec::new(),
            },
            RawStartupSignal {
                name: "Discord".to_string(),
                source: "registry_run_hkcu",
                command: "C:\\Users\\Alice\\AppData\\Local\\Discord\\Update.exe --processStart Discord.exe".to_string(),
                executable_path: Some("C:\\Users\\Alice\\AppData\\Local\\Discord\\Update.exe".to_string()),
                enabled: false,
                on_demand: false,
                bundle_ids: Vec::new(),
            },
        ];

        let mut items = vec![
            InstalledItem {
                id: "reg:hklm32:Steam".to_string(),
                name: "Steam".to_string(),
                kind: ItemKind::Program,
                source: ItemSource::RegistryHklm32,
                publisher: Some("Valve".to_string()),
                version: None,
                install_location: Some("C:\\Program Files (x86)\\Steam".to_string()),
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
            },
            InstalledItem {
                id: "reg:hkcu:Discord".to_string(),
                name: "Discord".to_string(),
                kind: ItemKind::Program,
                source: ItemSource::RegistryHkcu,
                publisher: Some("Discord Inc.".to_string()),
                version: None,
                install_location: Some("C:\\Users\\Alice\\AppData\\Local\\Discord".to_string()),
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
            },
        ];

        enrich_items_with_startup(&mut items, &signals);
        assert_eq!(items[0].startup_impact, StartupImpact::Active);
        assert_eq!(items[0].startup_entries.len(), 1);
        assert_eq!(items[1].startup_impact, StartupImpact::Disabled);
        assert_eq!(items[1].startup_entries.len(), 1);
    }

    #[test]
    fn scheduled_task_reads_enabled_from_settings_and_decodes_xml_entities() {
        let xml = r#"
<Task>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled></LogonTrigger>
    <TimeTrigger><Enabled>false</Enabled></TimeTrigger>
  </Triggers>
  <Settings>
    <Enabled>true</Enabled>
  </Settings>
  <Actions>
    <Exec>
      <Command>"C:\Program Files\R&amp;D Tools\agent.exe"</Command>
      <Arguments>--flag=&quot;ok&quot;</Arguments>
    </Exec>
  </Actions>
</Task>"#;

        let signal = parse_scheduled_task_xml("R&D Agent", xml).expect("parsed");
        assert!(signal.enabled);
        assert_eq!(
            signal.command,
            "\"C:\\Program Files\\R&D Tools\\agent.exe\" --flag=\"ok\""
        );
    }
}
