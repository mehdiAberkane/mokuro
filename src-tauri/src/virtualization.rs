//! Inventaire et gestion sécurisée des machines virtuelles (VMware, VirtualBox, Hyper-V/WSL,
//! UTM, Parallels) et des images / conteneurs Docker (MOK-95).
//!
//! Architecture zéro-confiance :
//! - le frontend reçoit des identifiants opaques et ne transmet jamais de chemin ni d'argument
//!   shell lors de l'ouverture ou de la suppression ;
//! - blocage strict de toute suppression sur une VM verrouillée (`.lck`) ou un conteneur/image
//!   Docker en cours d'exécution ;
//! - les VM locales sont envoyées vers la Corbeille réversible (jamais de suppression définitive
//!   silencieuse), les ressources Docker passent par `docker rm` / `docker rmi` sans `-f`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const MAX_WALK_DEPTH: usize = 6;
const MAX_WALK_ENTRIES: usize = 40_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualizationEngine {
    Docker,
    Vmware,
    Virtualbox,
    HypervWsl,
    Utm,
    Parallels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualizationItemKind {
    Vm,
    DockerImage,
    DockerContainer,
    DockerDisk,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualizationItem {
    pub id: String,
    pub engine: VirtualizationEngine,
    pub kind: VirtualizationItemKind,
    pub name: String,
    pub subtitle: Option<String>,
    pub size_bytes: u64,
    pub last_used_date: Option<String>,
    pub running: bool,
    pub running_reason: Option<String>,
    pub path: Option<String>,
    pub can_open_location: bool,
    pub can_delete: bool,
    pub delete_mode: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DockerStatus {
    pub installed: bool,
    pub cli_available: bool,
    pub daemon_running: bool,
    pub disk_path: Option<String>,
    pub disk_size_bytes: Option<u64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkippedSourceReason {
    FullDiskAccessRequired,
    PermissionDenied,
    ReadError,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedVirtualizationSource {
    pub label: String,
    pub path: String,
    pub reason: SkippedSourceReason,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualizationReport {
    pub items: Vec<VirtualizationItem>,
    pub total_bytes: u64,
    pub docker: DockerStatus,
    pub custom_dirs: Vec<String>,
    pub skipped_sources: Vec<SkippedVirtualizationSource>,
    pub scanned_at_ms: u64,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub enum StoredTarget {
    LocalVm {
        engine: VirtualizationEngine,
        name: String,
        path: PathBuf,
        running: bool,
        running_reason: Option<String>,
    },
    DockerImage {
        docker_id: String,
        running: bool,
        running_reason: Option<String>,
    },
    DockerContainer {
        docker_id: String,
        running: bool,
        running_reason: Option<String>,
    },
    ReadOnlyDisk {
        path: PathBuf,
    },
}

#[derive(Debug, Clone)]
pub struct VirtualizationScanOutput {
    pub report: VirtualizationReport,
    pub targets: HashMap<String, StoredTarget>,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn system_time_to_iso_date(time: SystemTime) -> Option<String> {
    let secs = time.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let days = (secs / 86_400) as i64;
    // Conversion calendrier civil (algorithme de Howard Hinnant)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    Some(format!("{year:04}-{m:02}-{d:02}"))
}

#[cfg(windows)]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() || crate::fs_guard::is_reparse_point_attr(meta.file_attributes())
}

#[cfg(not(windows))]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(unix)]
fn allocated_file_bytes(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let blocks = meta.blocks().saturating_mul(512);
    if blocks > 0 { blocks } else { meta.len() }
}

#[cfg(not(unix))]
fn allocated_file_bytes(meta: &fs::Metadata) -> u64 {
    meta.len()
}

#[derive(Default)]
struct DirStats {
    bytes: u64,
    latest_mtime: Option<SystemTime>,
    has_lock: bool,
    access_denied: bool,
    visited: usize,
}

#[derive(Debug, Clone)]
struct ProcessSnapshot {
    name: String,
    exe: Option<PathBuf>,
    cmd: Vec<String>,
}

fn collect_running_processes() -> Vec<ProcessSnapshot> {
    let Ok(mut system) = System::new() else {
        return Vec::new();
    };
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    system
        .processes()
        .values()
        .map(|proc| ProcessSnapshot {
            name: proc.name().to_string_lossy().into_owned(),
            exe: proc.exe().map(Path::to_path_buf),
            cmd: proc
                .cmd()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        })
        .collect()
}

fn detect_running_reason(
    engine: VirtualizationEngine,
    vm_path: &Path,
    vm_name: &str,
    has_lock: bool,
    processes: &[ProcessSnapshot],
) -> Option<String> {
    if has_lock {
        return Some("Verrou actif (.lck) détecté : VM en cours d'exécution.".to_string());
    }

    let vm_path_lower = vm_path.to_string_lossy().to_ascii_lowercase();
    let canonical_lower = fs::canonicalize(vm_path)
        .ok()
        .map(|p| p.to_string_lossy().to_ascii_lowercase());
    let file_name_lower = vm_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase());
    let vm_name_lower = vm_name.to_ascii_lowercase();

    for proc in processes {
        let proc_name_lower = proc.name.to_ascii_lowercase();
        let exe_lower = proc
            .exe
            .as_ref()
            .map(|p| p.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();

        // 1. Correspondance directe dans la ligne de commande (chemin de la VM ou bundle)
        let cmd_matches_vm = proc.cmd.iter().any(|arg| {
            let arg_lower = arg.to_ascii_lowercase();
            (!vm_path_lower.is_empty() && arg_lower.contains(&vm_path_lower))
                || canonical_lower
                    .as_deref()
                    .is_some_and(|c| !c.is_empty() && arg_lower.contains(c))
                || file_name_lower.as_deref().is_some_and(|fname| {
                    (fname.ends_with(".utm")
                        || fname.ends_with(".vmwarevm")
                        || fname.ends_with(".pvm"))
                        && arg_lower.contains(fname)
                })
        });
        if cmd_matches_vm {
            return Some(format!(
                "Processus actif détecté ({}) : VM en cours d'exécution.",
                proc.name
            ));
        }

        // VirtualBox : `VirtualBoxVM --startvm <nom>` ou `VBoxHeadless --startvm <nom>`
        if engine == VirtualizationEngine::Virtualbox
            && (proc_name_lower.contains("virtualboxvm")
                || proc_name_lower.contains("vboxheadless"))
            && proc.cmd.windows(2).any(|w| {
                let flag = w[0].to_ascii_lowercase();
                (flag == "--startvm" || flag == "-s") && w[1].to_ascii_lowercase() == vm_name_lower
            })
        {
            return Some(format!(
                "Processus VirtualBox actif ({}) : VM en cours d'exécution.",
                proc.name
            ));
        }

        // 2. Détection par processus hyperviseur (utile notamment pour UTM Apple Virtualization
        //    qui exécute la VM dans le processus UTM sans argument de chemin).
        match engine {
            VirtualizationEngine::Utm => {
                if proc_name_lower == "utm"
                    || proc_name_lower.starts_with("qemu-system-")
                    || proc_name_lower.contains("qemuhelper")
                    || exe_lower.contains("/utm.app/")
                {
                    return Some(
                        "UTM est en cours d'exécution : fermez UTM pour confirmer que la VM est arrêtée."
                            .to_string(),
                    );
                }
            }
            VirtualizationEngine::Parallels => {
                if proc_name_lower == "prl_vm_app" || proc_name_lower.contains("prl_vm_app") {
                    return Some(
                        "Processus Parallels (prl_vm_app) actif : VM en cours d'exécution."
                            .to_string(),
                    );
                }
            }
            VirtualizationEngine::Virtualbox => {
                if proc_name_lower.contains("virtualboxvm")
                    || proc_name_lower.contains("vboxheadless")
                {
                    return Some(
                        "Processus VirtualBox actif : fermez les VM VirtualBox avant suppression."
                            .to_string(),
                    );
                }
            }
            VirtualizationEngine::Vmware => {
                if proc_name_lower == "vmware-vmx" || proc_name_lower == "vmware-vmx.exe" {
                    return Some(
                        "Processus VMware (vmware-vmx) actif : VM en cours d'exécution."
                            .to_string(),
                    );
                }
            }
            VirtualizationEngine::Docker | VirtualizationEngine::HypervWsl => {}
        }
    }

    None
}

fn measure_vm_tree(path: &Path, depth: usize, cancel: &AtomicBool, stats: &mut DirStats) {
    if cancel.load(Ordering::Relaxed) || depth > MAX_WALK_DEPTH || stats.visited >= MAX_WALK_ENTRIES
    {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse(&meta) {
        return;
    }
    stats.visited += 1;

    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".lck") || lower == ".lck" {
            stats.has_lock = true;
        }
    }

    if let Ok(mtime) = meta.modified() {
        stats.latest_mtime = match stats.latest_mtime {
            Some(prev) if prev >= mtime => Some(prev),
            _ => Some(mtime),
        };
    }

    if meta.is_file() {
        stats.bytes = stats.bytes.saturating_add(allocated_file_bytes(&meta));
        return;
    }

    if meta.is_dir() {
        match fs::read_dir(path) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    if cancel.load(Ordering::Relaxed) || stats.visited >= MAX_WALK_ENTRIES {
                        break;
                    }
                    measure_vm_tree(&entry.path(), depth + 1, cancel, stats);
                }
            }
            Err(err) if err.kind() == ErrorKind::PermissionDenied => {
                stats.access_denied = true;
            }
            Err(_) => {}
        }
    }
}

fn detect_vm_in_dir(dir: &Path) -> Option<(VirtualizationEngine, String)> {
    let dir_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Machine virtuelle");
    let lower_dir = dir_name.to_ascii_lowercase();

    if lower_dir.ends_with(".vmwarevm") {
        let clean = dir_name
            .strip_suffix(".vmwarevm")
            .unwrap_or(dir_name)
            .to_string();
        return Some((VirtualizationEngine::Vmware, clean));
    }
    if lower_dir.ends_with(".utm") {
        let clean = dir_name
            .strip_suffix(".utm")
            .unwrap_or(dir_name)
            .to_string();
        return Some((VirtualizationEngine::Utm, clean));
    }
    if lower_dir.ends_with(".pvm") {
        let clean = dir_name
            .strip_suffix(".pvm")
            .unwrap_or(dir_name)
            .to_string();
        return Some((VirtualizationEngine::Parallels, clean));
    }

    let entries = fs::read_dir(dir).ok()?;
    let mut has_vmx = false;
    let mut has_vbox = false;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.ends_with(".vmx") {
            has_vmx = true;
            break;
        }
        if name.ends_with(".vbox") {
            has_vbox = true;
        }
    }

    if has_vmx {
        Some((VirtualizationEngine::Vmware, dir_name.to_string()))
    } else if has_vbox {
        Some((VirtualizationEngine::Virtualbox, dir_name.to_string()))
    } else {
        None
    }
}

fn has_live_lock(path: &Path) -> bool {
    let mut stats = DirStats::default();
    let never = AtomicBool::new(false);
    measure_vm_tree(path, 0, &never, &mut stats);
    stats.has_lock
}

#[derive(Debug, Clone)]
struct VmRoot {
    label: String,
    path: PathBuf,
    is_default: bool,
}

#[derive(Default)]
struct VmScanAccumulator {
    seen_paths: HashSet<PathBuf>,
    items: Vec<VirtualizationItem>,
    targets: HashMap<String, StoredTarget>,
    skipped_sources: Vec<SkippedVirtualizationSource>,
}

fn scan_vm_root(
    root: &VmRoot,
    can_read_protected: bool,
    processes: &[ProcessSnapshot],
    cancel: &AtomicBool,
    acc: &mut VmScanAccumulator,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }

    // Sur macOS, ne jamais toucher un dossier protégé par défaut sans l'accès complet au disque
    // afin d'éviter une demande d'autorisation macOS non sollicitée (MOK-143).
    if root.is_default
        && !can_read_protected
        && crate::fs_guard::is_protected_macos_path(&root.path)
    {
        acc.skipped_sources.push(SkippedVirtualizationSource {
            label: root.label.clone(),
            path: root.path.to_string_lossy().into_owned(),
            reason: SkippedSourceReason::FullDiskAccessRequired,
            detail: "Non lu sans l'accès complet au disque.".to_string(),
        });
        return;
    }

    let entries = match fs::read_dir(&root.path) {
        Ok(entries) => entries,
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            // Dossier absent : l'hyperviseur n'est simplement pas présent ici.
            return;
        }
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            acc.skipped_sources.push(SkippedVirtualizationSource {
                label: root.label.clone(),
                path: root.path.to_string_lossy().into_owned(),
                reason: SkippedSourceReason::PermissionDenied,
                detail: "Accès refusé à ce dossier par le système.".to_string(),
            });
            return;
        }
        Err(err) => {
            acc.skipped_sources.push(SkippedVirtualizationSource {
                label: root.label.clone(),
                path: root.path.to_string_lossy().into_owned(),
                reason: SkippedSourceReason::ReadError,
                detail: format!("Lecture impossible : {err}"),
            });
            return;
        }
    };

    for entry in entries.flatten() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_reparse(&meta) {
            continue;
        }

        if meta.is_dir() {
            if let Some((engine, name)) = detect_vm_in_dir(&path) {
                let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if !acc.seen_paths.insert(canonical) {
                    continue;
                }
                let mut stats = DirStats::default();
                measure_vm_tree(&path, 0, cancel, &mut stats);
                if stats.access_denied {
                    acc.skipped_sources.push(SkippedVirtualizationSource {
                        label: format!("{} ({name})", root.label),
                        path: path.to_string_lossy().into_owned(),
                        reason: SkippedSourceReason::PermissionDenied,
                        detail: "Taille partielle : certains sous-dossiers sont inaccessibles."
                            .to_string(),
                    });
                }
                let id = format!("vm:{}", acc.items.len() + 1);
                let running_reason =
                    detect_running_reason(engine, &path, &name, stats.has_lock, processes);
                let running = running_reason.is_some();
                let subtitle = match engine {
                    VirtualizationEngine::Vmware => Some("Machine virtuelle VMware".to_string()),
                    VirtualizationEngine::Virtualbox => {
                        Some("Machine virtuelle VirtualBox".to_string())
                    }
                    VirtualizationEngine::Utm => Some("Machine virtuelle UTM".to_string()),
                    VirtualizationEngine::Parallels => {
                        Some("Machine virtuelle Parallels Desktop".to_string())
                    }
                    _ => None,
                };
                acc.targets.insert(
                    id.clone(),
                    StoredTarget::LocalVm {
                        engine,
                        name: name.clone(),
                        path: path.clone(),
                        running,
                        running_reason: running_reason.clone(),
                    },
                );
                acc.items.push(VirtualizationItem {
                    id,
                    engine,
                    kind: VirtualizationItemKind::Vm,
                    name,
                    subtitle,
                    size_bytes: stats.bytes,
                    last_used_date: stats.latest_mtime.and_then(system_time_to_iso_date),
                    running,
                    running_reason,
                    path: Some(path.to_string_lossy().into_owned()),
                    can_open_location: true,
                    can_delete: !running,
                    delete_mode: "trash".to_string(),
                });
            }
        } else if meta.is_file() {
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".vhdx") || lower.ends_with(".vhd") {
                let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if !acc.seen_paths.insert(canonical) {
                    continue;
                }
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Disque Hyper-V")
                    .to_string();
                let id = format!("vm:{}", acc.items.len() + 1);
                acc.targets.insert(
                    id.clone(),
                    StoredTarget::LocalVm {
                        engine: VirtualizationEngine::HypervWsl,
                        name: name.clone(),
                        path: path.clone(),
                        running: false,
                        running_reason: None,
                    },
                );
                acc.items.push(VirtualizationItem {
                    id,
                    engine: VirtualizationEngine::HypervWsl,
                    kind: VirtualizationItemKind::Vm,
                    name,
                    subtitle: Some("Disque virtuel Hyper-V (.vhdx)".to_string()),
                    size_bytes: allocated_file_bytes(&meta),
                    last_used_date: meta.modified().ok().and_then(system_time_to_iso_date),
                    running: false,
                    running_reason: None,
                    path: Some(path.to_string_lossy().into_owned()),
                    can_open_location: true,
                    can_delete: true,
                    delete_mode: "trash".to_string(),
                });
            }
        }
    }
}

#[cfg(windows)]
fn scan_wsl_vhdx(
    cancel: &AtomicBool,
    seen_paths: &mut HashSet<PathBuf>,
    items: &mut Vec<VirtualizationItem>,
    targets: &mut HashMap<String, StoredTarget>,
) {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return;
    };

    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    let packages = local.join("Packages");
    if let Ok(entries) = fs::read_dir(&packages) {
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let vhdx = entry.path().join("LocalState").join("ext4.vhdx");
            if vhdx.is_file() {
                let pkg = entry.file_name().to_string_lossy().to_string();
                candidates.push((format!("WSL — {pkg}"), vhdx));
            }
        }
    }

    let wsl_root = local.join("wsl");
    if let Ok(entries) = fs::read_dir(&wsl_root) {
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let vhdx = entry.path().join("ext4.vhdx");
            if vhdx.is_file() {
                let distro = entry.file_name().to_string_lossy().to_string();
                candidates.push((format!("WSL — {distro}"), vhdx));
            }
        }
    }

    for (label, vhdx) in candidates {
        let canonical = fs::canonicalize(&vhdx).unwrap_or_else(|_| vhdx.clone());
        if !seen_paths.insert(canonical) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&vhdx) else {
            continue;
        };
        let id = format!("wsl:{}", items.len() + 1);
        targets.insert(
            id.clone(),
            StoredTarget::ReadOnlyDisk { path: vhdx.clone() },
        );
        items.push(VirtualizationItem {
            id,
            engine: VirtualizationEngine::HypervWsl,
            kind: VirtualizationItemKind::Vm,
            name: label,
            subtitle: Some("Distribution WSL 2 (désinstallez via `wsl --unregister`)".to_string()),
            size_bytes: allocated_file_bytes(&meta),
            last_used_date: meta.modified().ok().and_then(system_time_to_iso_date),
            running: false,
            running_reason: None,
            path: Some(vhdx.to_string_lossy().into_owned()),
            can_open_location: true,
            can_delete: false,
            delete_mode: "readonly".to_string(),
        });
    }
}

#[cfg(windows)]
fn default_vm_roots() -> Vec<VmRoot> {
    let mut roots = Vec::new();
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        roots.push(VmRoot {
            label: "VMware (Documents)".to_string(),
            path: profile.join("Documents").join("Virtual Machines"),
            is_default: true,
        });
        roots.push(VmRoot {
            label: "VMware".to_string(),
            path: profile.join("Virtual Machines"),
            is_default: true,
        });
        roots.push(VmRoot {
            label: "VirtualBox".to_string(),
            path: profile.join("VirtualBox VMs"),
            is_default: true,
        });
    }
    roots.push(VmRoot {
        label: "Hyper-V (Public)".to_string(),
        path: PathBuf::from(r"C:\Users\Public\Documents\Hyper-V\Virtual Hard Disks"),
        is_default: true,
    });
    roots.push(VmRoot {
        label: "Hyper-V (ProgramData)".to_string(),
        path: PathBuf::from(r"C:\ProgramData\Microsoft\Windows\Hyper-V\Virtual Hard Disks"),
        is_default: true,
    });
    roots
}

#[cfg(target_os = "macos")]
fn default_vm_roots() -> Vec<VmRoot> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
    {
        roots.push(VmRoot {
            label: "VMware Fusion".to_string(),
            path: home.join("Virtual Machines.localized"),
            is_default: true,
        });
        roots.push(VmRoot {
            label: "VMware Fusion (Documents)".to_string(),
            path: home.join("Documents").join("Virtual Machines.localized"),
            is_default: true,
        });
        roots.push(VmRoot {
            label: "VirtualBox".to_string(),
            path: home.join("VirtualBox VMs"),
            is_default: true,
        });
        roots.push(VmRoot {
            label: "UTM".to_string(),
            path: home
                .join("Library")
                .join("Containers")
                .join("com.utmapp.UTM")
                .join("Data")
                .join("Documents"),
            is_default: true,
        });
        roots.push(VmRoot {
            label: "Parallels Desktop".to_string(),
            path: home.join("Parallels"),
            is_default: true,
        });
    }
    roots.push(VmRoot {
        label: "Parallels Desktop (Partagé)".to_string(),
        path: PathBuf::from("/Users/Shared/Parallels"),
        is_default: true,
    });
    roots
}

#[cfg(not(any(windows, target_os = "macos")))]
fn default_vm_roots() -> Vec<VmRoot> {
    Vec::new()
}

fn find_docker_desktop_disk(
    can_read_protected: bool,
    skipped_sources: &mut Vec<SkippedVirtualizationSource>,
) -> Option<(PathBuf, u64)> {
    #[cfg(windows)]
    let candidates: Vec<PathBuf> = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|local| {
            vec![
                local
                    .join("Docker")
                    .join("wsl")
                    .join("disk")
                    .join("docker_data.vhdx"),
                local
                    .join("Docker")
                    .join("wsl")
                    .join("data")
                    .join("ext4.vhdx"),
            ]
        })
        .unwrap_or_default();

    #[cfg(target_os = "macos")]
    let candidates: Vec<PathBuf> = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .map(|home| {
            vec![
                home.join("Library")
                    .join("Containers")
                    .join("com.docker.docker")
                    .join("Data")
                    .join("vms")
                    .join("0")
                    .join("data")
                    .join("Docker.raw"),
            ]
        })
        .unwrap_or_default();

    #[cfg(not(any(windows, target_os = "macos")))]
    let candidates: Vec<PathBuf> = Vec::new();

    for path in candidates {
        if !can_read_protected && crate::fs_guard::is_protected_macos_path(&path) {
            skipped_sources.push(SkippedVirtualizationSource {
                label: "Disque virtuel Docker Desktop".to_string(),
                path: path.to_string_lossy().into_owned(),
                reason: SkippedSourceReason::FullDiskAccessRequired,
                detail: "Non lu sans l'accès complet au disque.".to_string(),
            });
            continue;
        }
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => {
                return Some((path, allocated_file_bytes(&meta)));
            }
            Err(err) if err.kind() == ErrorKind::PermissionDenied => {
                skipped_sources.push(SkippedVirtualizationSource {
                    label: "Disque virtuel Docker Desktop".to_string(),
                    path: path.to_string_lossy().into_owned(),
                    reason: SkippedSourceReason::PermissionDenied,
                    detail: "Accès refusé au disque virtuel Docker Desktop.".to_string(),
                });
            }
            _ => {}
        }
    }
    None
}

fn parse_docker_size(raw: &str) -> u64 {
    // Ex. "1.42GB", "512MB", "24.5kB", "0B", "12.3MB (virtual 1.2GB)"
    let token = raw.split_whitespace().next().unwrap_or("").trim();
    if token.is_empty() {
        return 0;
    }
    let idx = token
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(token.len());
    let num: f64 = token[..idx].parse().unwrap_or(0.0);
    let unit = token[idx..].to_ascii_lowercase();
    let mult: f64 = match unit.as_str() {
        "b" | "" => 1.0,
        "kb" | "kib" => 1_000.0,
        "mb" | "mib" => 1_000_000.0,
        "gb" | "gib" => 1_000_000_000.0,
        "tb" | "tib" => 1_000_000_000_000.0,
        _ => 1.0,
    };
    (num * mult).max(0.0) as u64
}

fn normalize_docker_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() >= 10
        && trimmed.as_bytes()[4] == b'-'
        && trimmed.as_bytes()[7] == b'-'
        && trimmed[..4].chars().all(|c| c.is_ascii_digit())
    {
        Some(trimmed[..10].to_string())
    } else {
        None
    }
}

#[derive(Debug, Deserialize)]
struct RawDockerImage {
    #[serde(rename = "ID")]
    id: Option<String>,
    #[serde(rename = "Repository")]
    repository: Option<String>,
    #[serde(rename = "Tag")]
    tag: Option<String>,
    #[serde(rename = "Size")]
    size: Option<String>,
    #[serde(rename = "CreatedAt")]
    created_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawDockerContainer {
    #[serde(rename = "ID")]
    id: Option<String>,
    #[serde(rename = "Names")]
    names: Option<String>,
    #[serde(rename = "Image")]
    image: Option<String>,
    #[serde(rename = "State")]
    state: Option<String>,
    #[serde(rename = "Status")]
    status: Option<String>,
    #[serde(rename = "Size")]
    size: Option<String>,
    #[serde(rename = "CreatedAt")]
    created_at: Option<String>,
}

fn parse_docker_payloads(
    images_ndjson: &str,
    containers_ndjson: &str,
) -> (Vec<VirtualizationItem>, HashMap<String, StoredTarget>) {
    let mut items = Vec::new();
    let mut targets = HashMap::new();
    let mut running_images: HashSet<String> = HashSet::new();

    for line in containers_ndjson.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ctr) = serde_json::from_str::<RawDockerContainer>(trimmed) else {
            continue;
        };
        let docker_id = ctr.id.unwrap_or_default().trim().to_string();
        if docker_id.is_empty() {
            continue;
        }
        let state = ctr.state.unwrap_or_default().to_ascii_lowercase();
        let running = state == "running" || state == "restarting" || state == "paused";
        let image_ref = ctr.image.unwrap_or_default().trim().to_string();
        if running && !image_ref.is_empty() {
            running_images.insert(image_ref.to_ascii_lowercase());
        }
        let name = ctr
            .names
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| docker_id.clone());
        let status_label = ctr.status.unwrap_or_else(|| state.clone());
        let id = format!("docker:ctr:{docker_id}");
        let running_reason = running.then(|| format!("Conteneur actif ({status_label})."));

        targets.insert(
            id.clone(),
            StoredTarget::DockerContainer {
                docker_id,
                running,
                running_reason: running_reason.clone(),
            },
        );
        items.push(VirtualizationItem {
            id,
            engine: VirtualizationEngine::Docker,
            kind: VirtualizationItemKind::DockerContainer,
            name,
            subtitle: Some(if image_ref.is_empty() {
                format!("Conteneur Docker · {status_label}")
            } else {
                format!("Conteneur ({image_ref}) · {status_label}")
            }),
            size_bytes: parse_docker_size(ctr.size.as_deref().unwrap_or("")),
            last_used_date: ctr.created_at.as_deref().and_then(normalize_docker_date),
            running,
            running_reason,
            path: None,
            can_open_location: false,
            can_delete: !running,
            delete_mode: "docker_rm".to_string(),
        });
    }

    let mut seen_images = HashSet::new();
    for line in images_ndjson.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(img) = serde_json::from_str::<RawDockerImage>(trimmed) else {
            continue;
        };
        let docker_id = img.id.unwrap_or_default().trim().to_string();
        if docker_id.is_empty() || !seen_images.insert(docker_id.clone()) {
            continue;
        }
        let repo = img.repository.unwrap_or_else(|| "<none>".to_string());
        let tag = img.tag.unwrap_or_else(|| "<none>".to_string());
        let full_name = if tag == "<none>" || tag.is_empty() {
            repo.clone()
        } else {
            format!("{repo}:{tag}")
        };
        let short_id = docker_id
            .strip_prefix("sha256:")
            .unwrap_or(&docker_id)
            .chars()
            .take(12)
            .collect::<String>();
        let running = running_images.contains(&full_name.to_ascii_lowercase())
            || running_images.contains(&repo.to_ascii_lowercase())
            || running_images.contains(&short_id.to_ascii_lowercase());
        let running_reason =
            running.then(|| "Image utilisée par un conteneur en cours d'exécution.".to_string());
        let id = format!("docker:img:{short_id}");

        targets.insert(
            id.clone(),
            StoredTarget::DockerImage {
                docker_id: docker_id.clone(),
                running,
                running_reason: running_reason.clone(),
            },
        );
        items.push(VirtualizationItem {
            id,
            engine: VirtualizationEngine::Docker,
            kind: VirtualizationItemKind::DockerImage,
            name: full_name,
            subtitle: Some(format!("Image Docker ({short_id})")),
            size_bytes: parse_docker_size(img.size.as_deref().unwrap_or("")),
            last_used_date: img.created_at.as_deref().and_then(normalize_docker_date),
            running,
            running_reason,
            path: None,
            can_open_location: false,
            can_delete: !running,
            delete_mode: "docker_rmi".to_string(),
        });
    }

    (items, targets)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

fn docker_known_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let mut candidates = vec![
            PathBuf::from("/usr/local/bin/docker"),
            PathBuf::from("/Applications/Docker.app/Contents/Resources/bin/docker"),
            PathBuf::from("/opt/homebrew/bin/docker"),
        ];
        if let Some(h) = home.filter(|h| h.is_absolute()) {
            candidates.push(h.join(".docker").join("bin").join("docker"));
        }
        candidates
    }

    #[cfg(windows)]
    {
        let _ = home;
        let mut candidates = Vec::new();
        if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            candidates.push(
                pf.join("Docker")
                    .join("Docker")
                    .join("resources")
                    .join("bin")
                    .join("docker.exe"),
            );
        }
        candidates
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = home;
        vec![
            PathBuf::from("/usr/bin/docker"),
            PathBuf::from("/usr/local/bin/docker"),
        ]
    }
}

fn resolve_docker_in(candidates: &[PathBuf], path_env: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(found) = candidates.iter().find(|p| is_executable_file(p)) {
        return Some(found.clone());
    }
    let bin_name = if cfg!(windows) {
        "docker.exe"
    } else {
        "docker"
    };
    if let Some(raw_path) = path_env {
        for dir in std::env::split_paths(raw_path) {
            let candidate = dir.join(bin_name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn find_docker_binary() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let candidates = docker_known_candidates(home.as_deref());
    resolve_docker_in(&candidates, std::env::var_os("PATH").as_deref())
}

fn docker_command_with_binary(
    docker_bin: &Path,
    args: &[&str],
) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new(docker_bin);
    cmd.args(args);
    #[cfg(target_os = "macos")]
    {
        // Depuis le Finder/Dock, le PATH est minimal (`/usr/bin:/bin:/usr/sbin:/sbin`).
        // On ajoute le dossier du binaire Docker et les emplacements standards pour que les
        // helpers Docker (ex. `docker-credential-desktop`) soient aussi résolus.
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(parent) = docker_bin.parent() {
            dirs.push(parent.to_path_buf());
        }
        for extra in [
            "/Applications/Docker.app/Contents/Resources/bin",
            "/usr/local/bin",
            "/opt/homebrew/bin",
        ] {
            let p = PathBuf::from(extra);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
        let base_path = std::env::var_os("PATH")
            .unwrap_or_else(|| std::ffi::OsString::from("/usr/bin:/bin:/usr/sbin:/sbin"));
        for dir in std::env::split_paths(&base_path) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
        if let Ok(joined) = std::env::join_paths(dirs) {
            cmd.env("PATH", joined);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
}

fn docker_command(args: &[&str]) -> std::io::Result<std::process::Output> {
    let docker_bin = find_docker_binary().ok_or_else(|| {
        std::io::Error::new(
            ErrorKind::NotFound,
            "Binaire `docker` introuvable dans les emplacements standards et le PATH.",
        )
    })?;
    docker_command_with_binary(&docker_bin, args)
}

fn scan_docker(
    can_read_protected: bool,
    items: &mut Vec<VirtualizationItem>,
    targets: &mut HashMap<String, StoredTarget>,
    skipped_sources: &mut Vec<SkippedVirtualizationSource>,
) -> DockerStatus {
    let disk = find_docker_desktop_disk(can_read_protected, skipped_sources);
    let disk_path = disk.as_ref().map(|(p, _)| p.to_string_lossy().into_owned());
    let disk_size_bytes = disk.as_ref().map(|(_, s)| *s);

    let Some(docker_bin) = find_docker_binary() else {
        return DockerStatus {
            installed: disk.is_some(),
            cli_available: false,
            daemon_running: false,
            disk_path,
            disk_size_bytes,
            note: disk.as_ref().map(|_| {
                "Disque virtuel Docker Desktop détecté, mais le binaire `docker` est introuvable dans les emplacements standards ou le PATH."
                    .to_string()
            }),
        };
    };

    let info_out = match docker_command_with_binary(
        &docker_bin,
        &["info", "--format", "{{.ServerVersion}}"],
    ) {
        Ok(out) => out,
        Err(_) => {
            return DockerStatus {
                installed: true,
                cli_available: false,
                daemon_running: false,
                disk_path,
                disk_size_bytes,
                note: Some(
                    "Le binaire `docker` a été trouvé mais n'a pas pu être exécuté.".to_string(),
                ),
            };
        }
    };

    if !info_out.status.success() {
        if let Some((path, size)) = disk {
            let id = "docker:disk".to_string();
            targets.insert(
                id.clone(),
                StoredTarget::ReadOnlyDisk { path: path.clone() },
            );
            items.push(VirtualizationItem {
                id,
                engine: VirtualizationEngine::Docker,
                kind: VirtualizationItemKind::DockerDisk,
                name: "Disque virtuel Docker Desktop".to_string(),
                subtitle: Some(
                    "Docker est éteint — démarrez Docker Desktop pour lister et nettoyer les images"
                        .to_string(),
                ),
                size_bytes: size,
                last_used_date: fs::symlink_metadata(&path)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(system_time_to_iso_date),
                running: false,
                running_reason: None,
                path: Some(path.to_string_lossy().into_owned()),
                can_open_location: true,
                can_delete: false,
                delete_mode: "readonly".to_string(),
            });
        }
        return DockerStatus {
            installed: true,
            cli_available: true,
            daemon_running: false,
            disk_path,
            disk_size_bytes,
            note: Some(
                "Docker est installé mais le daemon ne répond pas. Démarrez Docker Desktop pour inventorier les images et conteneurs."
                    .to_string(),
            ),
        };
    }

    let images_raw = docker_command_with_binary(
        &docker_bin,
        &["images", "--no-trunc", "--format", "{{json .}}"],
    )
    .ok()
    .filter(|o| o.status.success())
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();
    let containers_raw = docker_command_with_binary(
        &docker_bin,
        &["ps", "-a", "--size", "--format", "{{json .}}"],
    )
    .ok()
    .filter(|o| o.status.success())
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();

    let (docker_items, docker_targets) = parse_docker_payloads(&images_raw, &containers_raw);
    items.extend(docker_items);
    targets.extend(docker_targets);

    DockerStatus {
        installed: true,
        cli_available: true,
        daemon_running: true,
        disk_path,
        disk_size_bytes,
        note: None,
    }
}

pub fn scan_virtualization(
    custom_dirs: &[String],
    cancel: &AtomicBool,
) -> VirtualizationScanOutput {
    let mut acc = VmScanAccumulator::default();

    let can_read_protected = crate::full_disk_access::detect().can_read_protected();
    let processes = collect_running_processes();

    let mut roots = default_vm_roots();
    for raw in custom_dirs {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            roots.push(VmRoot {
                label: "Dossier personnalisé".to_string(),
                path: PathBuf::from(trimmed),
                is_default: false,
            });
        }
    }

    for root in &roots {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        scan_vm_root(root, can_read_protected, &processes, cancel, &mut acc);
    }

    #[cfg(windows)]
    if !cancel.load(Ordering::Relaxed) {
        scan_wsl_vhdx(
            cancel,
            &mut acc.seen_paths,
            &mut acc.items,
            &mut acc.targets,
        );
    }

    let docker = if cancel.load(Ordering::Relaxed) {
        DockerStatus {
            installed: false,
            cli_available: false,
            daemon_running: false,
            disk_path: None,
            disk_size_bytes: None,
            note: None,
        }
    } else {
        scan_docker(
            can_read_protected,
            &mut acc.items,
            &mut acc.targets,
            &mut acc.skipped_sources,
        )
    };

    acc.items.sort_by(|a, b| {
        b.size_bytes.cmp(&a.size_bytes).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });

    let total_bytes = acc.items.iter().fold(0u64, |acc_bytes, item| {
        acc_bytes.saturating_add(item.size_bytes)
    });
    let cancelled = cancel.load(Ordering::Relaxed);

    VirtualizationScanOutput {
        report: VirtualizationReport {
            items: acc.items,
            total_bytes,
            docker,
            custom_dirs: custom_dirs.to_vec(),
            skipped_sources: acc.skipped_sources,
            scanned_at_ms: now_epoch_ms(),
            cancelled,
        },
        targets: acc.targets,
    }
}

pub fn open_target_location(target: &StoredTarget) -> Result<(), String> {
    let path = match target {
        StoredTarget::LocalVm { path, .. } | StoredTarget::ReadOnlyDisk { path } => path,
        _ => return Err("Aucun emplacement local pour cet élément Docker.".to_string()),
    };
    if !path.exists() {
        return Err("L'emplacement n'existe plus sur le disque.".to_string());
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let clean = path.to_string_lossy().replace('/', "\\");
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        Command::new(system_root.join("explorer.exe"))
            .raw_arg(crate::disk_analyzer::explorer_select_raw_arg(&clean))
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Impossible d'ouvrir l'Explorateur : {err}"))
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Impossible d'ouvrir le Finder : {err}"))
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = path;
        Err("Ouverture d'emplacement non prise en charge sur cette plateforme.".to_string())
    }
}

pub fn delete_target(target: &StoredTarget) -> Result<String, String> {
    match target {
        StoredTarget::LocalVm {
            engine,
            name,
            path,
            running,
            running_reason,
        } => {
            let live_reason = detect_running_reason(
                *engine,
                path,
                name,
                has_live_lock(path),
                &collect_running_processes(),
            );
            if *running || live_reason.is_some() {
                return Err(live_reason
                    .or_else(|| running_reason.clone())
                    .unwrap_or_else(|| {
                        "Suppression bloquée : cette machine virtuelle semble en cours d'exécution."
                            .to_string()
                    }));
            }
            crate::disk_analyzer::trash_analyzed_file(path)?;
            Ok("Machine virtuelle envoyée vers la Corbeille (réversible).".to_string())
        }
        StoredTarget::DockerImage {
            docker_id,
            running,
            running_reason,
        } => {
            if *running {
                return Err(running_reason.clone().unwrap_or_else(|| {
                    "Suppression bloquée : cette image Docker est utilisée par un conteneur actif."
                        .to_string()
                }));
            }
            let out = docker_command(&["rmi", docker_id])
                .map_err(|err| format!("Impossible d'exécuter `docker rmi` : {err}"))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if stderr.is_empty() {
                    "Échec de `docker rmi` (image peut-être utilisée par un conteneur).".to_string()
                } else {
                    stderr
                });
            }
            Ok("Image Docker supprimée.".to_string())
        }
        StoredTarget::DockerContainer {
            docker_id,
            running,
            running_reason,
        } => {
            if *running {
                return Err(running_reason.clone().unwrap_or_else(|| {
                    "Suppression bloquée : arrêtez le conteneur avant de le supprimer.".to_string()
                }));
            }
            let out = docker_command(&["rm", docker_id])
                .map_err(|err| format!("Impossible d'exécuter `docker rm` : {err}"))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if stderr.is_empty() {
                    "Échec de `docker rm`.".to_string()
                } else {
                    stderr
                });
            }
            Ok("Conteneur Docker supprimé.".to_string())
        }
        StoredTarget::ReadOnlyDisk { .. } => Err(
            "Cet élément est en lecture seule : utilisez Docker Desktop ou `wsl --unregister`."
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mokuro-virt-{tag}-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn parses_docker_sizes_reliably() {
        assert_eq!(parse_docker_size("1.5GB"), 1_500_000_000);
        assert_eq!(parse_docker_size("256MB"), 256_000_000);
        assert_eq!(parse_docker_size("12.5kB (virtual 500MB)"), 12_500);
        assert_eq!(parse_docker_size("0B"), 0);
    }

    #[test]
    fn parses_docker_images_and_containers_and_blocks_running_items() {
        let containers = concat!(
            r#"{"ID":"c111","Names":"web-app","Image":"nginx:latest","State":"running","Status":"Up 2 hours","Size":"12MB","CreatedAt":"2026-12-20 10:00:00 +0100 CET"}"#,
            "\n",
            r#"{"ID":"c222","Names":"old-job","Image":"alpine:3.20","State":"exited","Status":"Exited (0) 3 days ago","Size":"2MB","CreatedAt":"2026-12-10 08:00:00 +0100 CET"}"#,
        );
        let images = concat!(
            r#"{"ID":"sha256:aaaa111122223333","Repository":"nginx","Tag":"latest","Size":"187MB","CreatedAt":"2026-12-01 09:00:00 +0100 CET"}"#,
            "\n",
            r#"{"ID":"sha256:bbbb444455556666","Repository":"ubuntu","Tag":"24.04","Size":"78.1MB","CreatedAt":"2026-11-15 09:00:00 +0100 CET"}"#,
        );

        let (items, _) = parse_docker_payloads(images, containers);
        let running_ctr = items.iter().find(|i| i.name == "web-app").unwrap();
        assert!(running_ctr.running);
        assert!(!running_ctr.can_delete);

        let stopped_ctr = items.iter().find(|i| i.name == "old-job").unwrap();
        assert!(!stopped_ctr.running);
        assert!(stopped_ctr.can_delete);

        let used_img = items.iter().find(|i| i.name == "nginx:latest").unwrap();
        assert!(used_img.running);
        assert!(!used_img.can_delete);

        let unused_img = items.iter().find(|i| i.name == "ubuntu:24.04").unwrap();
        assert!(!unused_img.running);
        assert!(unused_img.can_delete);
        assert_eq!(unused_img.size_bytes, 78_100_000);
    }

    #[test]
    fn scans_vmware_and_virtualbox_folders_and_blocks_locked_vm() {
        let root = temp_dir("vm-scan");
        let vmware = root.join("Ubuntu-Dev");
        fs::create_dir_all(&vmware).unwrap();
        fs::write(vmware.join("Ubuntu.vmx"), b"config.version = \"8\"").unwrap();
        fs::write(vmware.join("Ubuntu.vmdk"), vec![b'x'; 4096]).unwrap();
        fs::write(vmware.join("Ubuntu.vmx.lck"), b"lock").unwrap();

        let vbox = root.join("Debian-Test");
        fs::create_dir_all(&vbox).unwrap();
        fs::write(vbox.join("Debian.vbox"), b"<VirtualBox/>").unwrap();
        fs::write(vbox.join("Debian.vdi"), vec![b'y'; 2048]).unwrap();

        let cancel = AtomicBool::new(false);
        let mut acc = VmScanAccumulator::default();
        let vm_root = VmRoot {
            label: "Test".to_string(),
            path: root.clone(),
            is_default: false,
        };
        scan_vm_root(&vm_root, true, &[], &cancel, &mut acc);

        assert!(acc.skipped_sources.is_empty());
        assert_eq!(acc.items.len(), 2);
        let vm_item = acc.items.iter().find(|i| i.name == "Ubuntu-Dev").unwrap();
        assert_eq!(vm_item.engine, VirtualizationEngine::Vmware);
        assert!(vm_item.running);
        assert!(!vm_item.can_delete);
        assert!(delete_target(acc.targets.get(&vm_item.id).unwrap()).is_err());

        let vbox_item = acc.items.iter().find(|i| i.name == "Debian-Test").unwrap();
        assert_eq!(vbox_item.engine, VirtualizationEngine::Virtualbox);
        assert!(!vbox_item.running);
        assert!(vbox_item.can_delete);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_docker_binary_outside_path() {
        let dir = temp_dir("docker-bin");
        let fake_docker = dir.join(if cfg!(windows) {
            "docker.exe"
        } else {
            "docker"
        });
        fs::write(&fake_docker, b"#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&fake_docker).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&fake_docker, perms).unwrap();
        }

        // PATH minimal (comme depuis le Finder) : ne contient pas `dir`.
        let minimal_path = OsStr::new("/usr/bin:/bin");
        let found = resolve_docker_in(std::slice::from_ref(&fake_docker), Some(minimal_path));
        assert_eq!(found.as_deref(), Some(fake_docker.as_path()));

        // Sans candidat connu ni présence dans PATH : None.
        let missing = dir.join("missing-docker");
        let not_found = resolve_docker_in(&[missing], Some(minimal_path));
        assert!(not_found.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_root_produces_no_skipped_note() {
        let root = temp_dir("missing-root");
        let absent = root.join("does-not-exist");
        let cancel = AtomicBool::new(false);
        let mut acc = VmScanAccumulator::default();
        let vm_root = VmRoot {
            label: "Absent".to_string(),
            path: absent,
            is_default: false,
        };
        scan_vm_root(&vm_root, true, &[], &cancel, &mut acc);
        assert!(acc.items.is_empty());
        assert!(acc.skipped_sources.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_root_records_permission_denied_note() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("unreadable-root");
        let locked = root.join("Restricted");
        fs::create_dir_all(&locked).unwrap();
        let mut perms = fs::metadata(&locked).unwrap().permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&locked, perms).unwrap();

        let cancel = AtomicBool::new(false);
        let mut acc = VmScanAccumulator::default();
        let vm_root = VmRoot {
            label: "Dossier restreint".to_string(),
            path: locked.clone(),
            is_default: false,
        };
        scan_vm_root(&vm_root, true, &[], &cancel, &mut acc);

        // Restaurer les permissions avant nettoyage
        let mut restore = fs::metadata(&locked).unwrap().permissions();
        restore.set_mode(0o755);
        fs::set_permissions(&locked, restore).unwrap();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(acc.skipped_sources.len(), 1);
        assert_eq!(
            acc.skipped_sources[0].reason,
            SkippedSourceReason::PermissionDenied
        );
        assert_eq!(acc.skipped_sources[0].label, "Dossier restreint");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn protected_macos_default_root_is_skipped_without_full_disk_access() {
        let Some(home) = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute())
        else {
            return;
        };
        let utm_root = VmRoot {
            label: "UTM".to_string(),
            path: home
                .join("Library")
                .join("Containers")
                .join("com.utmapp.UTM")
                .join("Data")
                .join("Documents"),
            is_default: true,
        };
        let cancel = AtomicBool::new(false);
        let mut acc = VmScanAccumulator::default();

        scan_vm_root(&utm_root, false, &[], &cancel, &mut acc);

        assert!(acc.items.is_empty());
        assert_eq!(acc.skipped_sources.len(), 1);
        assert_eq!(
            acc.skipped_sources[0].reason,
            SkippedSourceReason::FullDiskAccessRequired
        );
        assert!(
            acc.skipped_sources[0]
                .detail
                .contains("accès complet au disque")
        );
    }

    #[test]
    fn detects_running_utm_parallels_and_virtualbox_via_processes() {
        let utm_path =
            PathBuf::from("/Users/test/Library/Containers/com.utmapp.UTM/Data/Documents/Linux.utm");
        let utm_qemu = vec![ProcessSnapshot {
            name: "qemu-system-aarch64".to_string(),
            exe: Some(PathBuf::from(
                "/Applications/UTM.app/Contents/XPCServices/QEMUHelper.xpc/Contents/MacOS/qemu-system-aarch64",
            )),
            cmd: vec![
                "qemu-system-aarch64".to_string(),
                "-drive".to_string(),
                format!("file={}/Data/disk.qcow2", utm_path.display()),
            ],
        }];
        assert!(
            detect_running_reason(
                VirtualizationEngine::Utm,
                &utm_path,
                "Linux",
                false,
                &utm_qemu
            )
            .is_some()
        );

        let utm_app_only = vec![ProcessSnapshot {
            name: "UTM".to_string(),
            exe: Some(PathBuf::from("/Applications/UTM.app/Contents/MacOS/UTM")),
            cmd: vec!["/Applications/UTM.app/Contents/MacOS/UTM".to_string()],
        }];
        assert!(
            detect_running_reason(
                VirtualizationEngine::Utm,
                &utm_path,
                "Linux",
                false,
                &utm_app_only,
            )
            .is_some()
        );

        let parallels_path = PathBuf::from("/Users/test/Parallels/Windows 11.pvm");
        let parallels_proc = vec![ProcessSnapshot {
            name: "prl_vm_app".to_string(),
            exe: None,
            cmd: vec!["prl_vm_app".to_string()],
        }];
        assert!(
            detect_running_reason(
                VirtualizationEngine::Parallels,
                &parallels_path,
                "Windows 11",
                false,
                &parallels_proc,
            )
            .is_some()
        );

        let vbox_path = PathBuf::from("/Users/test/VirtualBox VMs/Debian");
        let vbox_proc = vec![ProcessSnapshot {
            name: "VirtualBoxVM".to_string(),
            exe: None,
            cmd: vec![
                "VirtualBoxVM".to_string(),
                "--startvm".to_string(),
                "Debian".to_string(),
            ],
        }];
        assert!(
            detect_running_reason(
                VirtualizationEngine::Virtualbox,
                &vbox_path,
                "Debian",
                false,
                &vbox_proc,
            )
            .is_some()
        );

        assert!(
            detect_running_reason(VirtualizationEngine::Utm, &utm_path, "Linux", false, &[])
                .is_none()
        );
    }
}
