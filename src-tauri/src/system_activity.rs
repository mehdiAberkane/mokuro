//! Mesure en direct de l'activité du PC (MOK-84) : RAM, CPU, swap et top 5 des applications
//! gourmandes en RAM et en processeur (Windows et macOS).
//!
//! Vie privée & performance :
//! - Lecture en mémoire uniquement (rien n'est persisté sur disque).
//! - Ne collecte jamais ni ligne de commande, ni chemin d'exécutable, ni variables d'environnement
//!   (`ProcessRefreshKind::nothing().with_memory().with_cpu()`).
//! - Conserve l'état `sysinfo::System` côté Rust pour calculer la charge CPU réelle entre deux
//!   mesures ; la première lecture renvoie `cpu_percent: None` pour éviter toute valeur faussée.
//! - Sur macOS, utilise le même calcul `host_statistics64` que le widget (`MemoryUsage.swift`)
//!   afin que les chiffres concordent avec le Moniteur d'activité.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, System};

const TOP_APPS_LIMIT: usize = 5;

/// Application (ou processus regroupé) dans le classement RAM ou CPU.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopAppUsage {
    pub name: String,
    pub memory_bytes: u64,
    pub cpu_percent: Option<f32>,
    pub process_count: usize,
}

/// Instantané d'activité système envoyé au tableau de bord.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemActivitySnapshot {
    pub ram_used_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub ram_percent: Option<f32>,
    pub cpu_percent: Option<f32>,
    pub swap_used_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub top_ram: Vec<TopAppUsage>,
    pub top_cpu: Vec<TopAppUsage>,
    pub cpu_ready: bool,
    pub sampled_at_ms: u64,
}

struct ActivityState {
    sys: Option<System>,
    has_baseline: bool,
    last_sample: Option<Instant>,
}

/// État persistant géré par Tauri pour calculer la charge CPU entre deux lectures.
pub struct SystemActivityMonitor {
    state: Mutex<ActivityState>,
}

impl Default for SystemActivityMonitor {
    fn default() -> Self {
        Self {
            state: Mutex::new(ActivityState {
                sys: None,
                has_baseline: false,
                last_sample: None,
            }),
        }
    }
}

/// Normalise un nom de processus brut afin de regrouper les processus multi-processus d'une même
/// application (navigateurs, Electron, etc.) sans exposer de chemin ni de ligne de commande.
pub fn normalize_app_group_name(raw_name: &str) -> Option<String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Ne jamais exposer de chemin si un OS en glissait un dans le nom de processus.
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    if base.is_empty() {
        return None;
    }

    let without_exe = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".EXE"))
        .unwrap_or(base);
    let lower = without_exe.to_ascii_lowercase();

    // Exclure le processus d'inactivité Windows (qui affiche ~90% quand le CPU ne fait rien).
    if matches!(
        lower.as_str(),
        "system idle process" | "idle" | "memory compression"
    ) {
        return None;
    }

    let mapped = match lower.as_str() {
        "msedge" => "Microsoft Edge",
        "msedgewebview2" => "WebView2 (Edge)",
        "chrome" | "google chrome" => "Google Chrome",
        "firefox" => "Mozilla Firefox",
        "brave" | "brave browser" => "Brave",
        "opera" => "Opera",
        "vivaldi" => "Vivaldi",
        "arc" => "Arc",
        "safari" => "Safari",
        "code" | "code - insiders" => "Visual Studio Code",
        "discord" | "discordptb" | "discordcanary" => "Discord",
        "spotify" => "Spotify",
        "steam" | "steamwebhelper" | "steamservice" => "Steam",
        "slack" => "Slack",
        "obsidian" => "Obsidian",
        "teams" | "ms-teams" => "Microsoft Teams",
        "explorer" => "Explorateur Windows",
        "dwm" => "Gestionnaire de fenêtres (DWM)",
        "svchost" => "Hôte de services Windows",
        "antigravity" => "Antigravity",
        _ => {
            // Regroupement des helpers macOS/Electron (`Foo Helper`, `Foo Helper (Renderer)`, …)
            if let Some((prefix, _)) = without_exe.split_once(" Helper")
                && !prefix.trim().is_empty()
            {
                return Some(prefix.trim().to_string());
            }
            return Some(without_exe.to_string());
        }
    };

    Some(mapped.to_string())
}

/// Agrège une liste `(nom_brut, memoire_octets, cpu_pct_par_coeur)` en top 5 RAM et top 5 CPU.
pub fn aggregate_top_apps(
    samples: impl IntoIterator<Item = (String, u64, f32)>,
    cpu_cores: usize,
    include_cpu: bool,
) -> (Vec<TopAppUsage>, Vec<TopAppUsage>) {
    let cores = cpu_cores.max(1) as f32;
    let mut grouped: HashMap<String, (u64, f32, usize)> = HashMap::new();

    for (raw_name, mem, cpu) in samples {
        let Some(group_name) = normalize_app_group_name(&raw_name) else {
            continue;
        };
        let entry = grouped.entry(group_name).or_insert((0, 0.0, 0));
        entry.0 = entry.0.saturating_add(mem);
        if cpu.is_finite() && cpu > 0.0 {
            entry.1 += cpu;
        }
        entry.2 += 1;
    }

    let mut all: Vec<TopAppUsage> = grouped
        .into_iter()
        .map(|(name, (memory_bytes, raw_cpu, process_count))| {
            let cpu_percent = if include_cpu {
                let normalized = (raw_cpu / cores).clamp(0.0, 100.0);
                Some((normalized * 10.0).round() / 10.0)
            } else {
                None
            };
            TopAppUsage {
                name,
                memory_bytes,
                cpu_percent,
                process_count,
            }
        })
        .collect();

    all.sort_by(|a, b| {
        b.memory_bytes.cmp(&a.memory_bytes).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    let top_ram: Vec<TopAppUsage> = all
        .iter()
        .filter(|e| e.memory_bytes > 0)
        .take(TOP_APPS_LIMIT)
        .cloned()
        .collect();

    let top_cpu = if include_cpu {
        all.sort_by(|a, b| {
            let ac = a.cpu_percent.unwrap_or(0.0);
            let bc = b.cpu_percent.unwrap_or(0.0);
            bc.total_cmp(&ac)
                .then_with(|| b.memory_bytes.cmp(&a.memory_bytes))
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
        });
        all.into_iter()
            .filter(|e| e.cpu_percent.unwrap_or(0.0) > 0.0)
            .take(TOP_APPS_LIMIT)
            .collect()
    } else {
        Vec::new()
    };

    (top_ram, top_cpu)
}

/// Calcule la RAM utilisée sur macOS avec exactement la même formule `host_statistics64` que
/// `macos-widget/Sources/MemoryUsage.swift` (applications hors purgeable + câblée + compressée).
#[cfg(target_os = "macos")]
fn read_macos_memory_used_bytes(total_bytes: u64) -> Option<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct VmStatistics64 {
        free_count: u32,
        active_count: u32,
        inactive_count: u32,
        wire_count: u32,
        zero_fill_count: u64,
        reactivations: u64,
        pageins: u64,
        pageouts: u64,
        faults: u64,
        cow_faults: u64,
        lookups: u64,
        hits: u64,
        purges: u64,
        purgeable_count: u32,
        speculative_count: u32,
        decompressions: u64,
        compressions: u64,
        swapins: u64,
        swapouts: u64,
        compressor_page_count: u32,
        throttled_count: u32,
        external_page_count: u32,
        internal_page_count: u32,
        total_uncompressed_pages_in_compressor: u64,
    }

    const _: () = assert!(std::mem::size_of::<VmStatistics64>() == 38 * 4);
    const HOST_VM_INFO64: i32 = 4;
    const KERN_SUCCESS: i32 = 0;

    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_page_size(host: u32, out_page_size: *mut usize) -> i32;
        fn host_statistics64(
            host: u32,
            flavor: i32,
            host_info_out: *mut i32,
            host_info_out_cnt: *mut u32,
        ) -> i32;
    }

    let host = unsafe { mach_host_self() };
    let mut page_size: usize = 0;
    if unsafe { host_page_size(host, &mut page_size) } != KERN_SUCCESS || page_size == 0 {
        return None;
    }

    let mut stats = VmStatistics64::default();
    let mut count: u32 =
        (std::mem::size_of::<VmStatistics64>() / std::mem::size_of::<i32>()) as u32;
    let res = unsafe {
        host_statistics64(
            host,
            HOST_VM_INFO64,
            (&mut stats as *mut VmStatistics64).cast::<i32>(),
            &mut count,
        )
    };
    if res != KERN_SUCCESS {
        return None;
    }

    let applications =
        u64::from(stats.internal_page_count).saturating_sub(u64::from(stats.purgeable_count));
    let pages = applications
        .saturating_add(u64::from(stats.wire_count))
        .saturating_add(u64::from(stats.compressor_page_count));
    let used = pages.saturating_mul(page_size as u64);
    Some(if total_bytes > 0 {
        used.min(total_bytes)
    } else {
        used
    })
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Effectue une lecture d'activité système en direct (non bloquante, en mémoire uniquement).
pub fn read_system_activity(
    monitor: &SystemActivityMonitor,
) -> Result<SystemActivitySnapshot, String> {
    let mut state = monitor
        .state
        .lock()
        .map_err(|_| "Moniteur d'activité système temporairement indisponible.".to_string())?;

    let now = Instant::now();
    let cpu_ready = state.has_baseline
        && state
            .last_sample
            .is_some_and(|prev| now.duration_since(prev).as_millis() >= 200);

    if state.sys.is_none() {
        let created = System::new()
            .map_err(|e| format!("Impossible d'initialiser la lecture système : {e}"))?;
        state.sys = Some(created);
    }
    let sys = state
        .sys
        .as_mut()
        .ok_or_else(|| "Moniteur système indisponible.".to_string())?;

    sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());
    sys.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage());
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory().with_cpu(),
    );

    let ram_total_raw = sys.total_memory();
    let ram_total_bytes = (ram_total_raw > 0).then_some(ram_total_raw);

    #[cfg(target_os = "macos")]
    let ram_used_bytes = ram_total_bytes.map(|total| {
        read_macos_memory_used_bytes(total).unwrap_or_else(|| sys.used_memory().min(total))
    });

    #[cfg(not(target_os = "macos"))]
    let ram_used_bytes = ram_total_bytes.map(|total| sys.used_memory().min(total));

    let ram_percent = match (ram_used_bytes, ram_total_bytes) {
        (Some(used), Some(total)) if total > 0 => {
            let pct = ((used as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32;
            Some((pct * 10.0).round() / 10.0)
        }
        _ => None,
    };

    let swap_total_raw = sys.total_swap();
    let swap_total_bytes = (swap_total_raw > 0).then_some(swap_total_raw);
    let swap_used_bytes = swap_total_bytes.map(|total| sys.used_swap().min(total));

    let cpu_percent = if cpu_ready {
        let raw = sys.global_cpu_usage();
        if raw.is_finite() {
            let clamped = raw.clamp(0.0, 100.0);
            Some((clamped * 10.0).round() / 10.0)
        } else {
            None
        }
    } else {
        None
    };

    let cpu_cores = sys.cpus().len().max(1);
    let process_samples: Vec<(String, u64, f32)> = sys
        .processes()
        .values()
        .map(|proc_| {
            (
                proc_.name().to_string_lossy().into_owned(),
                proc_.memory(),
                proc_.cpu_usage(),
            )
        })
        .collect();

    state.has_baseline = true;
    state.last_sample = Some(now);

    let (top_ram, top_cpu) = aggregate_top_apps(process_samples, cpu_cores, cpu_ready);

    Ok(SystemActivitySnapshot {
        ram_used_bytes,
        ram_total_bytes,
        ram_percent,
        cpu_percent,
        swap_used_bytes,
        swap_total_bytes,
        top_ram,
        top_cpu,
        cpu_ready,
        sampled_at_ms: now_unix_ms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_groups_browsers_and_helpers_without_paths() {
        assert_eq!(
            normalize_app_group_name("msedge.exe").as_deref(),
            Some("Microsoft Edge")
        );
        assert_eq!(
            normalize_app_group_name("Google Chrome Helper (Renderer)").as_deref(),
            Some("Google Chrome")
        );
        assert_eq!(
            normalize_app_group_name("C:\\Users\\Alice\\AppData\\discord.exe").as_deref(),
            Some("Discord")
        );
        assert!(normalize_app_group_name("System Idle Process").is_none());
        assert!(normalize_app_group_name("   ").is_none());
    }

    #[test]
    fn aggregates_top_ram_and_cpu_and_hides_cpu_before_baseline() {
        let samples = vec![
            ("msedge.exe".to_string(), 300_000_000, 40.0),
            ("msedge.exe".to_string(), 200_000_000, 20.0),
            ("Code.exe".to_string(), 800_000_000, 80.0),
            ("System Idle Process".to_string(), 0, 700.0),
            ("spotify.exe".to_string(), 150_000_000, 4.0),
        ];

        // Avant la 2e mesure : top_ram présent, top_cpu vide
        let (ram0, cpu0) = aggregate_top_apps(samples.clone(), 8, false);
        assert_eq!(ram0[0].name, "Visual Studio Code");
        assert_eq!(ram0[1].name, "Microsoft Edge");
        assert_eq!(ram0[1].memory_bytes, 500_000_000);
        assert_eq!(ram0[1].process_count, 2);
        assert!(ram0[0].cpu_percent.is_none());
        assert!(cpu0.is_empty());

        // Après la 2e mesure : CPU normalisé par 8 cœurs (80/8 = 10.0%, 60/8 = 7.5%)
        let (ram1, cpu1) = aggregate_top_apps(samples, 8, true);
        assert_eq!(ram1.len(), 3);
        assert_eq!(cpu1[0].name, "Visual Studio Code");
        assert_eq!(cpu1[0].cpu_percent, Some(10.0));
        assert_eq!(cpu1[1].name, "Microsoft Edge");
        assert_eq!(cpu1[1].cpu_percent, Some(7.5));
    }

    #[test]
    fn first_monitor_read_reports_ram_and_waits_for_second_read_for_cpu() {
        let monitor = SystemActivityMonitor::default();
        let first = read_system_activity(&monitor).expect("first read");
        assert!(first.ram_total_bytes.is_some());
        assert!(first.ram_used_bytes.is_some());
        assert!(!first.cpu_ready);
        assert!(first.cpu_percent.is_none());
        assert!(first.top_cpu.is_empty());
    }
}
