//! Gestionnaire réversible des éléments au démarrage (MOK-75).
//!
//! - **Windows** :
//!   - Clés Registre `HKCU/HKLM\...\Run` et `WOW6432Node\...\Run`, et dossiers `Shell:Startup`
//!     pilotés via le drapeau officiel `Explorer\StartupApproved\{Run,Run32,StartupFolder}`
//!     (nativement synchronisé avec le Gestionnaire des tâches, sans jamais supprimer la clé ou
//!     le raccourci). Élévation UAC (`ShellExecuteExW` + `runas`) uniquement si nécessaire pour HKLM.
//!   - Tâches planifiées de connexion/démarrage activées/désactivées via `schtasks.exe /Change`.
//! - **macOS** :
//!   - Agents utilisateur `~/Library/LaunchAgents` pilotés via `/bin/launchctl enable|disable gui/<uid>/<label>`
//!     (100 % réversible, sans jamais supprimer le `.plist`).
//!   - Agents système `/Library/LaunchAgents` et `/Library/LaunchDaemons` affichés en lecture seule
//!     avec raccourci vers *Réglages Système → Ouverture*.
//! - **Sécurité** :
//!   - Identifiants opaques par session (`StartupManagerStore`) : le frontend ne transmet jamais
//!     de chemin, clé de Registre ou nom de tâche arbitraire.
//!   - Protection des composants système critiques et antivirus contre la désactivation.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[cfg(windows)]
use std::env;
#[cfg(windows)]
use std::fs;
#[cfg(windows)]
use std::path::PathBuf;

/// Source technique d'un élément de démarrage géré.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupEntryKind {
    RegistryRunHkcu,
    RegistryRunHklm,
    RegistryRun32Hklm,
    StartupFolderUser,
    StartupFolderCommon,
    ScheduledTask,
    LaunchAgentUser,
    LaunchAgentSystem,
    LaunchDaemon,
}

/// Élément de démarrage exposé au frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedStartupEntry {
    pub id: String,
    pub name: String,
    pub source: StartupEntryKind,
    pub scope: String,
    pub command: String,
    pub executable_path: Option<String>,
    pub enabled: bool,
    pub on_demand: bool,
    pub can_toggle: bool,
    pub requires_admin: bool,
    pub protected: bool,
    pub protected_reason: Option<String>,
    pub readonly_reason: Option<String>,
}

/// Rapport complet de l'état des éléments au démarrage.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupManagerReport {
    pub entries: Vec<ManagedStartupEntry>,
    pub platform: String,
    pub supports_login_items_shortcut: bool,
    pub notes: Vec<String>,
}

/// Résultat d'une bascule activé/désactivé.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupToggleResult {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub message: String,
}

#[derive(Debug, Clone)]
enum StartupBackendTarget {
    #[cfg(windows)]
    WinRegistryApproved {
        hklm: bool,
        approved_subkey: &'static str,
        value_name: String,
    },
    #[cfg(windows)]
    WinScheduledTask { task_path: String },
    #[cfg(target_os = "macos")]
    MacUserLaunchAgent { label: String },
    #[cfg_attr(windows, allow(dead_code))]
    ReadOnly,
}

#[derive(Debug, Clone)]
struct StoredStartupTarget {
    name: String,
    protected: bool,
    protected_reason: Option<String>,
    can_toggle: bool,
    readonly_reason: Option<String>,
    target: StartupBackendTarget,
}

/// Registre en mémoire des IDs opaques de démarrage de la dernière collecte.
#[derive(Default)]
pub struct StartupManagerStore {
    targets: Mutex<HashMap<String, StoredStartupTarget>>,
}

impl StartupManagerStore {
    fn replace(&self, map: HashMap<String, StoredStartupTarget>) {
        if let Ok(mut guard) = self.targets.lock() {
            *guard = map;
        }
    }

    fn get(&self, id: &str) -> Option<StoredStartupTarget> {
        self.targets
            .lock()
            .ok()
            .and_then(|guard| guard.get(id).cloned())
    }
}

/// Construit les 12 octets officiels de `Explorer\StartupApproved\*` (Windows 8/10/11).
/// - Activé : octet 0 = `0x02`, octets 1..12 = `0x00`.
/// - Désactivé : octet 0 = `0x03`, octets 1..4 = `0x00`, octets 4..12 = `FILETIME` (little-endian).
pub fn build_startup_approved_bytes(enable: bool, now_filetime: u64) -> [u8; 12] {
    let mut bytes = [0u8; 12];
    if enable {
        bytes[0] = 0x02;
    } else {
        bytes[0] = 0x03;
        bytes[4..12].copy_from_slice(&now_filetime.to_le_bytes());
    }
    bytes
}

/// Détermine si un élément de démarrage correspond à un composant système critique ou antivirus
/// qui ne doit jamais être désactivé depuis Mokuro.
pub fn classify_protected_entry(
    name: &str,
    command: &str,
    executable_path: Option<&str>,
) -> Option<&'static str> {
    let name_l = name.to_ascii_lowercase();
    let cmd_l = command.to_ascii_lowercase();
    let exe_l = executable_path.unwrap_or("").to_ascii_lowercase();

    // macOS : tous les composants natifs Apple
    if name_l.starts_with("com.apple.") {
        return Some("Composant système Apple protégé contre la désactivation.");
    }

    // Antivirus & EDR connus (Windows & macOS)
    const SECURITY_MARKERS: &[&str] = &[
        "securityhealth",
        "windowsdefender",
        "windows defender",
        "msmpeng",
        "windefend",
        "smartscreen",
        "crowdstrike",
        "sentinelone",
        "malwarebytes",
        "kaspersky",
        "bitdefender",
        "eset",
        "norton",
        "symantec",
        "mcafee",
        "avast",
        "avg",
        "sophos",
        "f-secure",
        "trellix",
        "carbonblack",
        "cybereason",
        "defender",
    ];
    if SECURITY_MARKERS
        .iter()
        .any(|m| name_l.contains(m) || cmd_l.contains(m) || exe_l.contains(m))
    {
        return Some("Composant de sécurité ou antivirus protégé contre la désactivation.");
    }

    // Composants système critiques Windows
    const SYSTEM_MARKERS: &[&str] = &[
        "ctfmon.exe",
        "securityhealthsystray.exe",
        "userinit.exe",
        "winlogon.exe",
        "lsass.exe",
        "bitlocker",
    ];
    if SYSTEM_MARKERS
        .iter()
        .any(|m| name_l.contains(m) || cmd_l.contains(m) || exe_l.contains(m))
    {
        return Some("Composant système Windows essentiel protégé.");
    }

    None
}

/// Valide un label `launchd` macOS avant de le transmettre à `/bin/launchctl`.
pub fn is_valid_launchd_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 255
        && !label.starts_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Valide un chemin de tâche planifiée Windows avant de le transmettre à `schtasks.exe`.
pub fn is_valid_windows_task_path(task_path: &str) -> bool {
    task_path.starts_with('\\')
        && task_path.len() >= 2
        && task_path.len() <= 260
        && !task_path.contains("..")
        && !task_path.contains('"')
        && !task_path.chars().any(char::is_control)
}

/// Collecte tous les éléments de démarrage gérables sur la machine locale et met à jour le store.
pub fn list_managed_startup_entries(store: &StartupManagerStore) -> StartupManagerReport {
    let mut entries = Vec::new();
    let mut targets = HashMap::new();
    let mut notes = Vec::new();

    #[cfg(windows)]
    {
        collect_windows_managed_entries(&mut entries, &mut targets);
        notes.push(
            "Les modifications Registre et dossier Démarrage utilisent le mécanisme officiel Windows (StartupApproved), synchronisé avec le Gestionnaire des tâches."
                .to_string(),
        );
    }

    #[cfg(target_os = "macos")]
    {
        collect_macos_managed_entries(&mut entries, &mut targets);
        notes.push(
            "Les agents utilisateur (~/Library/LaunchAgents) peuvent être activés ou désactivés directement de façon réversible via launchctl."
                .to_string(),
        );
        notes.push(
            "Les éléments d'ouverture modernes (SMAppService, macOS 13+) et les démons système se gèrent dans Réglages Système → Général → Ouverture."
                .to_string(),
        );
    }

    // Tri stable : actifs d'abord, puis par nom insensible à la casse.
    entries.sort_by(|a, b| {
        b.enabled.cmp(&a.enabled).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });

    store.replace(targets);

    StartupManagerReport {
        entries,
        platform: if cfg!(windows) {
            "windows".to_string()
        } else if cfg!(target_os = "macos") {
            "macos".to_string()
        } else {
            "other".to_string()
        },
        supports_login_items_shortcut: cfg!(target_os = "macos"),
        notes,
    }
}

/// Active ou désactive de façon réversible un élément de démarrage identifié par son ID opaque.
pub fn toggle_startup_entry(
    store: &StartupManagerStore,
    id: &str,
    enable: bool,
) -> Result<StartupToggleResult, String> {
    let stored = store
        .get(id)
        .ok_or_else(|| "Élément de démarrage introuvable. Actualisez la liste.".to_string())?;

    if stored.protected {
        return Err(stored.protected_reason.unwrap_or_else(|| {
            "Cet élément système ou de sécurité est protégé et ne peut pas être modifié."
                .to_string()
        }));
    }

    if !stored.can_toggle {
        return Err(stored
            .readonly_reason
            .unwrap_or_else(|| "Cet élément est en lecture seule depuis Mokuro.".to_string()));
    }

    match &stored.target {
        #[cfg(windows)]
        StartupBackendTarget::WinRegistryApproved {
            hklm,
            approved_subkey,
            value_name,
        } => {
            apply_windows_startup_approved(*hklm, approved_subkey, value_name, enable)?;
        }
        #[cfg(windows)]
        StartupBackendTarget::WinScheduledTask { task_path } => {
            apply_windows_scheduled_task_state(task_path, enable)?;
        }
        #[cfg(target_os = "macos")]
        StartupBackendTarget::MacUserLaunchAgent { label } => {
            apply_macos_user_agent_state(label, enable)?;
        }
        StartupBackendTarget::ReadOnly => {
            return Err("Cet élément est en lecture seule depuis Mokuro.".to_string());
        }
    }

    let action_verb = if enable { "réactivé" } else { "désactivé" };
    Ok(StartupToggleResult {
        id: id.to_string(),
        name: stored.name.clone(),
        enabled: enable,
        message: format!(
            "« {} » a été {action_verb} au démarrage (modification réversible).",
            stored.name
        ),
    })
}

/// Ouvre le panneau *Réglages Système → Général → Ouverture* sous macOS.
pub fn open_macos_login_items_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
            .spawn()
            .map_err(|e| format!("Impossible d'ouvrir les Réglages Système : {e}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        Err("Ce raccourci est uniquement disponible sous macOS.".to_string())
    }
}

// ---------------------------------------------------------------------------
// Implémentation Windows
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn current_windows_filetime() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let unix_100ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().saturating_mul(10_000_000) + u64::from(d.subsec_nanos() / 100))
        .unwrap_or(0);
    unix_100ns.saturating_add(EPOCH_DIFF_100NS)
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
            crate::startup::is_startup_approved_enabled(&val.bytes),
        );
    }
    map
}

#[cfg(windows)]
fn collect_windows_managed_entries(
    entries: &mut Vec<ManagedStartupEntry>,
    targets: &mut HashMap<String, StoredStartupTarget>,
) {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let mut next_id = 1usize;
    let mut push_entry = |name: String,
                          source: StartupEntryKind,
                          scope: &str,
                          command: String,
                          executable_path: Option<String>,
                          enabled: bool,
                          requires_admin: bool,
                          target: StartupBackendTarget| {
        let protected_reason =
            classify_protected_entry(&name, &command, executable_path.as_deref())
                .map(ToString::to_string);
        let protected = protected_reason.is_some();
        let can_toggle = !protected && !matches!(target, StartupBackendTarget::ReadOnly);
        let id = format!("su-{next_id}");
        next_id += 1;

        targets.insert(
            id.clone(),
            StoredStartupTarget {
                name: name.clone(),
                protected,
                protected_reason: protected_reason.clone(),
                can_toggle,
                readonly_reason: None,
                target,
            },
        );
        entries.push(ManagedStartupEntry {
            id,
            name,
            source,
            scope: scope.to_string(),
            command,
            executable_path,
            enabled,
            on_demand: false,
            can_toggle,
            requires_admin,
            protected,
            protected_reason,
            readonly_reason: None,
        });
    };

    // 1. Clés Registre Run & WOW6432Node\Run
    let reg_sources = [
        (
            HKEY_CURRENT_USER,
            false,
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
            StartupEntryKind::RegistryRunHkcu,
            "user",
        ),
        (
            HKEY_LOCAL_MACHINE,
            true,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
            StartupEntryKind::RegistryRunHklm,
            "system",
        ),
        (
            HKEY_LOCAL_MACHINE,
            true,
            "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32",
            StartupEntryKind::RegistryRun32Hklm,
            "system",
        ),
    ];

    for (hive, is_hklm, run_path, approved_path, kind, scope) in reg_sources {
        let approved = read_approved_map(hive, approved_path);
        let Ok(run_key) = RegKey::predef(hive).open_subkey_with_flags(run_path, KEY_READ) else {
            continue;
        };
        for (val_name, _) in run_key.enum_values().flatten() {
            let Ok(cmd) = run_key.get_value::<String, _>(&val_name) else {
                continue;
            };
            let Some(cleaned_cmd) = crate::models::clean_opt_string(Some(&cmd)) else {
                continue;
            };
            let enabled = approved
                .get(&val_name.to_ascii_lowercase())
                .copied()
                .unwrap_or(true);
            let executable_path = crate::startup::extract_command_executable(&cleaned_cmd);

            push_entry(
                val_name.clone(),
                kind,
                scope,
                cleaned_cmd,
                executable_path,
                enabled,
                is_hklm,
                StartupBackendTarget::WinRegistryApproved {
                    hklm: is_hklm,
                    approved_subkey: approved_path,
                    value_name: val_name,
                },
            );
        }
    }

    // 2. Dossiers Shell:Startup (utilisateur et global)
    let mut folders: Vec<(PathBuf, bool, &'static str, StartupEntryKind, &str)> = Vec::new();
    if let Ok(appdata) = env::var("APPDATA") {
        folders.push((
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Startup"),
            false,
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
            StartupEntryKind::StartupFolderUser,
            "user",
        ));
    }
    let program_data = env::var("PROGRAMDATA").unwrap_or_else(|_| "C:\\ProgramData".to_string());
    folders.push((
        PathBuf::from(program_data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("StartUp"),
        true,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
        StartupEntryKind::StartupFolderCommon,
        "system",
    ));

    for (dir, is_hklm, approved_path, kind, scope) in folders {
        let hive = if is_hklm {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        let approved = read_approved_map(hive, approved_path);
        let Ok(dir_entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in dir_entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file()
                || meta.len() == 0
                || meta.len() > 256 * 1024
                || crate::fs_guard::should_skip_entry_metadata(&meta)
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
            let command = path.to_string_lossy().to_string();
            let executable_path = if lower.ends_with(".exe") {
                path.to_str().and_then(crate::models::normalize_path)
            } else {
                None
            };

            push_entry(
                stem,
                kind,
                scope,
                command,
                executable_path,
                enabled,
                is_hklm,
                StartupBackendTarget::WinRegistryApproved {
                    hklm: is_hklm,
                    approved_subkey: approved_path,
                    value_name: file_name,
                },
            );
        }
    }

    // 3. Tâches planifiées avec déclencheur LogonTrigger / BootTrigger (hors Microsoft\)
    let tasks_root = PathBuf::from(format!("{}\\Tasks", crate::actions::system_dir()));
    if tasks_root.is_dir() {
        let mut stack: Vec<(PathBuf, String, usize)> = vec![(tasks_root, String::new(), 0)];
        let mut visited = 0usize;

        while let Some((dir, rel_prefix, depth)) = stack.pop() {
            if depth > 3 || visited > 400 {
                continue;
            }
            let Ok(dir_entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in dir_entries.flatten() {
                visited += 1;
                if visited > 400 {
                    break;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if crate::fs_guard::should_skip_entry_metadata(&meta) {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
                    continue;
                };
                let task_rel = format!("{rel_prefix}\\{name}");

                if meta.is_dir() {
                    if depth == 0 && name.eq_ignore_ascii_case("microsoft") {
                        continue;
                    }
                    stack.push((path, task_rel, depth + 1));
                } else if meta.is_file()
                    && meta.len() > 0
                    && meta.len() <= 256 * 1024
                    && let Ok(bytes) = fs::read(&path)
                    && let Some(xml) = decode_task_xml(&bytes)
                    && let Some(sig) = crate::startup::parse_scheduled_task_xml(&name, &xml)
                    && is_valid_windows_task_path(&task_rel)
                {
                    push_entry(
                        sig.name,
                        StartupEntryKind::ScheduledTask,
                        "system",
                        sig.command,
                        sig.executable_path,
                        sig.enabled,
                        true,
                        StartupBackendTarget::WinScheduledTask {
                            task_path: task_rel,
                        },
                    );
                }
            }
        }
    }
}

#[cfg(windows)]
fn decode_task_xml(bytes: &[u8]) -> Option<String> {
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

#[cfg(windows)]
fn apply_windows_startup_approved(
    hklm: bool,
    approved_subkey: &str,
    value_name: &str,
    enable: bool,
) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_BINARY};
    use winreg::{RegKey, RegValue};

    if value_name.is_empty() || value_name.len() > 260 || value_name.chars().any(char::is_control) {
        return Err("Nom d'entrée de démarrage invalide.".to_string());
    }

    let bytes = build_startup_approved_bytes(enable, current_windows_filetime());
    let root = if hklm {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };

    let direct = RegKey::predef(root)
        .create_subkey(approved_subkey)
        .and_then(|(key, _)| {
            key.set_raw_value(
                value_name,
                &RegValue {
                    bytes: std::borrow::Cow::Borrowed(&bytes),
                    vtype: REG_BINARY,
                },
            )
        });

    match direct {
        Ok(()) => Ok(()),
        Err(err) if hklm && err.kind() == std::io::ErrorKind::PermissionDenied => {
            let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
            let full_key = format!("HKLM\\{approved_subkey}");
            let reg_exe = format!("{}\\reg.exe", crate::actions::system_dir());
            let args = vec![
                "add".to_string(),
                full_key,
                "/v".to_string(),
                value_name.to_string(),
                "/t".to_string(),
                "REG_BINARY".to_string(),
                "/d".to_string(),
                hex,
                "/f".to_string(),
            ];
            run_elevated_windows_tool(&reg_exe, &args)
        }
        Err(err) => Err(format!(
            "Impossible de modifier le registre de démarrage : {err}"
        )),
    }
}

#[cfg(windows)]
fn apply_windows_scheduled_task_state(task_path: &str, enable: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !is_valid_windows_task_path(task_path) {
        return Err("Chemin de tâche planifiée invalide.".to_string());
    }

    let schtasks = format!("{}\\schtasks.exe", crate::actions::system_dir());
    let flag = if enable { "/ENABLE" } else { "/DISABLE" };

    let status = Command::new(&schtasks)
        .args(["/Change", "/TN", task_path, flag])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    if let Ok(output) = status
        && output.status.success()
    {
        return Ok(());
    }

    // Repli avec élévation UAC si la tâche requiert des droits administrateur
    let args = vec![
        "/Change".to_string(),
        "/TN".to_string(),
        task_path.to_string(),
        flag.to_string(),
    ];
    run_elevated_windows_tool(&schtasks, &args)
}

#[cfg(windows)]
fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..backslashes * 2 + 1 {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..backslashes * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

#[cfg(windows)]
fn run_elevated_windows_tool(exe_path: &str, args: &[String]) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    let verb = to_wide("runas");
    let file = to_wide(exe_path);
    let params_str = args
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let params = to_wide(&params_str);

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_HIDE;

    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        return Err(
            "Autorisation administrateur (UAC) refusée ou annulée par l'utilisateur.".to_string(),
        );
    }

    if !info.hProcess.is_null() {
        let wait = unsafe { WaitForSingleObject(info.hProcess, 30_000) };
        let mut exit_code: u32 = 1;
        let got = unsafe { GetExitCodeProcess(info.hProcess, &mut exit_code) };
        unsafe { CloseHandle(info.hProcess) };
        if wait != 0 {
            return Err("Délai dépassé lors de la modification administrateur.".to_string());
        }
        if got == 0 || exit_code != 0 {
            return Err(format!(
                "La modification système a échoué (code {exit_code})."
            ));
        }
    }
    let _ = null_mut::<std::ffi::c_void>();
    Ok(())
}

// ---------------------------------------------------------------------------
// Implémentation macOS
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn collect_macos_managed_entries(
    entries: &mut Vec<ManagedStartupEntry>,
    targets: &mut HashMap<String, StoredStartupTarget>,
) {
    let signals = crate::mac_startup::collect_signals();
    for (idx, sig) in signals.into_iter().enumerate() {
        let id = format!("su-{}", idx + 1);
        let (source, scope, is_user_agent) = match sig.source {
            "launch_agent_user" => (StartupEntryKind::LaunchAgentUser, "user", true),
            "launch_agent" => (StartupEntryKind::LaunchAgentSystem, "system", false),
            _ => (StartupEntryKind::LaunchDaemon, "system", false),
        };
        let protected_reason =
            classify_protected_entry(&sig.name, &sig.command, sig.executable_path.as_deref())
                .map(ToString::to_string);
        let protected = protected_reason.is_some();

        let (can_toggle, readonly_reason, target) = if protected {
            (false, None, StartupBackendTarget::ReadOnly)
        } else if is_user_agent && is_valid_launchd_label(&sig.name) {
            (
                true,
                None,
                StartupBackendTarget::MacUserLaunchAgent {
                    label: sig.name.clone(),
                },
            )
        } else {
            (
                false,
                Some(
                    "Élément système (/Library) : utilisez Réglages Système → Ouverture pour le modifier."
                        .to_string(),
                ),
                StartupBackendTarget::ReadOnly,
            )
        };

        targets.insert(
            id.clone(),
            StoredStartupTarget {
                name: sig.name.clone(),
                protected,
                protected_reason: protected_reason.clone(),
                can_toggle,
                readonly_reason: readonly_reason.clone(),
                target,
            },
        );
        entries.push(ManagedStartupEntry {
            id,
            name: sig.name,
            source,
            scope: scope.to_string(),
            command: sig.command,
            executable_path: sig.executable_path,
            enabled: sig.enabled,
            on_demand: sig.on_demand,
            can_toggle,
            requires_admin: !is_user_agent,
            protected,
            protected_reason,
            readonly_reason,
        });
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_user_agent_state(label: &str, enable: bool) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    if !is_valid_launchd_label(label) {
        return Err("Identifiant d'agent launchd invalide.".to_string());
    }

    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "Dossier utilisateur introuvable.".to_string())?;
    let uid = std::fs::metadata(&home)
        .map(|m| m.uid())
        .map_err(|e| format!("Impossible de déterminer l'UID utilisateur : {e}"))?;

    let verb = if enable { "enable" } else { "disable" };
    let target = format!("gui/{uid}/{label}");

    let output = Command::new("/bin/launchctl")
        .args([verb, &target])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Impossible d'exécuter launchctl : {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!(
                "launchctl {verb} a échoué (code {:?}).",
                output.status.code()
            )
        } else {
            format!("launchctl {verb} a échoué : {stderr}")
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup::is_startup_approved_enabled;

    #[test]
    fn encodes_startup_approved_bytes_compatibly_with_decoder() {
        let enabled = build_startup_approved_bytes(true, 133_500_000_000_000_000);
        assert!(is_startup_approved_enabled(&enabled));
        assert_eq!(enabled[0], 0x02);
        assert_eq!(&enabled[1..], &[0u8; 11]);

        let ft: u64 = 133_500_000_000_000_000;
        let disabled = build_startup_approved_bytes(false, ft);
        assert!(!is_startup_approved_enabled(&disabled));
        assert_eq!(disabled[0], 0x03);
        assert_eq!(&disabled[4..12], &ft.to_le_bytes());
    }

    #[test]
    fn protects_antivirus_and_critical_system_entries() {
        assert!(
            classify_protected_entry(
                "SecurityHealth",
                "C:\\Windows\\system32\\SecurityHealthSystray.exe",
                Some("C:\\Windows\\system32\\SecurityHealthSystray.exe"),
            )
            .is_some()
        );
        assert!(
            classify_protected_entry(
                "com.apple.Finder",
                "/System/Library/CoreServices/Finder",
                None
            )
            .is_some()
        );
        assert!(
            classify_protected_entry(
                "Malwarebytes Tray",
                "C:\\Program Files\\Malwarebytes\\mbam.exe",
                None
            )
            .is_some()
        );
        assert!(
            classify_protected_entry(
                "Discord",
                "C:\\Users\\demo\\AppData\\Local\\Discord\\Update.exe --processStart Discord.exe",
                Some("C:\\Users\\demo\\AppData\\Local\\Discord\\Update.exe"),
            )
            .is_none()
        );
    }

    #[test]
    fn validates_launchd_labels_and_windows_task_paths() {
        assert!(is_valid_launchd_label("com.spotify.client.startup"));
        assert!(!is_valid_launchd_label("-evil"));
        assert!(!is_valid_launchd_label("com.acme;rm -rf /"));
        assert!(!is_valid_launchd_label(""));

        assert!(is_valid_windows_task_path("\\DiscordUpdateTask"));
        assert!(is_valid_windows_task_path("\\Vendor\\My App Updater"));
        assert!(!is_valid_windows_task_path("NoLeadingSlash"));
        assert!(!is_valid_windows_task_path("\\..\\evil"));
        assert!(!is_valid_windows_task_path("\\Bad\"Quote"));
    }

    #[test]
    fn rejects_unknown_or_protected_ids_in_store() {
        let store = StartupManagerStore::default();
        assert!(toggle_startup_entry(&store, "unknown-id", false).is_err());

        let mut map = HashMap::new();
        map.insert(
            "su-protected".to_string(),
            StoredStartupTarget {
                name: "SecurityHealth".to_string(),
                protected: true,
                protected_reason: Some("Protégé".to_string()),
                can_toggle: false,
                readonly_reason: None,
                target: StartupBackendTarget::ReadOnly,
            },
        );
        store.replace(map);
        let err = toggle_startup_entry(&store, "su-protected", false).unwrap_err();
        assert!(err.contains("Protégé"));
    }
}
