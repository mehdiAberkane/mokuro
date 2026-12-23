//! Lecture en lecture seule des températures matérielles (CPU, GPU, disques, batterie)
//! sous Windows et macOS (MOK-63) :
//! - aucun pilote noyau tiers (pas de WinRing0) ;
//! - aucune élévation de droits silencieuse ;
//! - aucune commande externe lancée avec des arguments venant de l'interface ;
//! - les capteurs illisibles ne sont jamais remplacés par des valeurs inventées.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SensorKind {
    Cpu,
    Gpu,
    Disk,
    Battery,
    Motherboard,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThermalLevel {
    Normal,
    Warm,
    Critical,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TemperatureSensor {
    pub id: String,
    pub label: String,
    pub kind: SensorKind,
    pub celsius: f32,
    pub level: ThermalLevel,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TemperaturesReport {
    pub sensors: Vec<TemperatureSensor>,
    /// Tous les capteurs, quand `sensors` n'en garde qu'un résumé (macOS). Vide sinon.
    pub details: Vec<TemperatureSensor>,
    pub sampled_at_ms: u64,
    /// Explication neutre si certains capteurs (ex. CPU Windows sans pilote noyau) sont indisponibles.
    pub note: Option<String>,
}

/// Interface testable de lecture de capteurs thermiques.
pub trait TemperatureProvider {
    fn read_sensors(&self) -> Vec<TemperatureSensor>;
}

/// Classifie une température en `Normal`, `Warm` ou `Critical` selon le type de composant.
pub fn classify_thermal_level(kind: SensorKind, celsius: f32) -> ThermalLevel {
    let (warm, critical) = match kind {
        SensorKind::Disk | SensorKind::Battery => (50.0, 65.0),
        SensorKind::Cpu | SensorKind::Gpu | SensorKind::Motherboard | SensorKind::Other => {
            (70.0, 85.0)
        }
    };
    if celsius >= critical {
        ThermalLevel::Critical
    } else if celsius >= warm {
        ThermalLevel::Warm
    } else {
        ThermalLevel::Normal
    }
}

/// Déduit la catégorie d'un capteur à partir de son libellé système.
pub fn classify_sensor_kind(label: &str) -> SensorKind {
    let lower = label.to_ascii_lowercase();
    if lower.contains("gpu")
        || lower.contains("radeon")
        || lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("gtx")
        || lower.contains("graphics")
    {
        SensorKind::Gpu
    } else if lower.contains("cpu")
        || lower.contains("core")
        || lower.contains("package")
        || lower.contains("die")
        || lower.contains("pmu tdie")
        || lower.contains("soc")
        || lower.contains("peci")
        || lower.contains("tctl")
        || lower.contains("acpi")
        || lower.contains("thermal")
    {
        SensorKind::Cpu
    } else if lower.contains("nvme")
        || lower.contains("ssd")
        || lower.contains("hdd")
        || lower.contains("disk")
        || lower.contains("drive")
        || lower.contains("nand")
    {
        SensorKind::Disk
    } else if lower.contains("battery") || lower.contains("batterie") || lower.contains("gas gauge")
    {
        SensorKind::Battery
    } else if lower.contains("board")
        || lower.contains("pch")
        || lower.contains("vrm")
        || lower.contains("motherboard")
        || lower.contains("ambient")
    {
        SensorKind::Motherboard
    } else {
        SensorKind::Other
    }
}

/// Valide qu'une lecture thermique est physiquement plausible (exclut NaN, 0°C figé, valeurs aberrantes).
fn is_plausible_celsius(c: f32) -> bool {
    c.is_finite() && (-15.0..=140.0).contains(&c) && c.abs() > 0.05
}

fn kind_sort_rank(kind: SensorKind) -> u8 {
    match kind {
        SensorKind::Cpu => 0,
        SensorKind::Gpu => 1,
        SensorKind::Disk => 2,
        SensorKind::Battery => 3,
        SensorKind::Motherboard => 4,
        SensorKind::Other => 5,
    }
}

/// Résume les dizaines de capteurs d'un Mac : une ligne par composant, avec la valeur la plus chaude.
/// Rend `(résumé, tous les capteurs)`, ou les capteurs tels quels si aucun composant n'est reconnu.
fn summarize_mac_sensors(
    mut sensors: Vec<TemperatureSensor>,
) -> (Vec<TemperatureSensor>, Vec<TemperatureSensor>) {
    // Un capteur non relié répond une valeur fixe, légèrement négative.
    sensors.retain(|s| s.celsius > 0.0);
    let has_gpu = sensors.iter().any(|s| s.kind == SensorKind::Gpu);
    let summary: Vec<TemperatureSensor> = [
        // Sans capteur graphique distinct, processeur et graphique partagent la même puce.
        (SensorKind::Cpu, if has_gpu { "Processeur" } else { "Puce" }),
        (SensorKind::Gpu, "Carte graphique"),
        (SensorKind::Disk, "Disque"),
        (SensorKind::Battery, "Batterie"),
    ]
    .into_iter()
    .filter_map(|(kind, label)| {
        let hottest = sensors
            .iter()
            .filter(|s| s.kind == kind)
            .max_by(|a, b| a.celsius.total_cmp(&b.celsius))?;
        Some(TemperatureSensor {
            id: format!("mac:{label}"),
            label: label.to_string(),
            ..hottest.clone()
        })
    })
    .collect();
    if summary.is_empty() {
        (sensors, Vec::new())
    } else {
        (summary, sensors)
    }
}

/// Construit un rapport trié et dédupliqué à partir d'un fournisseur de capteurs.
pub fn build_temperatures_report(
    provider: &dyn TemperatureProvider,
    sampled_at_ms: u64,
) -> TemperaturesReport {
    let mut sensors: Vec<TemperatureSensor> = provider
        .read_sensors()
        .into_iter()
        .filter(|s| is_plausible_celsius(s.celsius))
        .map(|mut s| {
            s.celsius = (s.celsius * 10.0).round() / 10.0;
            s.level = classify_thermal_level(s.kind, s.celsius);
            s
        })
        .collect();

    sensors.sort_by(|a, b| {
        kind_sort_rank(a.kind)
            .cmp(&kind_sort_rank(b.kind))
            .then_with(|| {
                a.label
                    .to_ascii_lowercase()
                    .cmp(&b.label.to_ascii_lowercase())
            })
    });

    let (sensors, details) = if cfg!(target_os = "macos") {
        summarize_mac_sensors(sensors)
    } else {
        (sensors, Vec::new())
    };

    let has_cpu = sensors.iter().any(|s| s.kind == SensorKind::Cpu);
    let note = if sensors.is_empty() {
        Some(
            "Aucun capteur thermique n'est lisible sans droits administrateur ni pilote noyau sur cette machine."
                .to_string(),
        )
    } else if cfg!(windows) && !has_cpu {
        Some(
            "Capteur processeur non exposé par Windows sans pilote noyau tiers (aucun pilote tiers embarqué par sécurité)."
                .to_string(),
        )
    } else {
        None
    };

    TemperaturesReport {
        sensors,
        details,
        sampled_at_ms,
        note,
    }
}

/// Fournisseur système réel (Windows : disques NVMe/SATA sans droits admin + NVIDIA NVML + sysinfo ;
/// macOS : capteurs Apple Silicon IOHID / Intel SMC via sysinfo).
pub struct SystemTemperatureProvider;

impl TemperatureProvider for SystemTemperatureProvider {
    fn read_sensors(&self) -> Vec<TemperatureSensor> {
        let mut sensors = Vec::new();

        #[cfg(windows)]
        {
            sensors.extend(read_windows_disk_temperatures());
            sensors.extend(read_windows_nvidia_gpu_temperatures());
        }

        sensors.extend(read_sysinfo_components());
        sensors
    }
}

/// Lit les composants thermiques exposés par `sysinfo` (Apple Silicon IOHID / Intel SMC sous macOS,
/// zones thermiques WMI si accessibles sous Windows).
fn read_sysinfo_components() -> Vec<TemperatureSensor> {
    use sysinfo::Components;

    let Ok(components) = Components::new_with_refreshed_list() else {
        return Vec::new();
    };
    let mut out = Vec::new();

    for (idx, comp) in components.iter().enumerate() {
        let Some(temp) = comp.temperature() else {
            continue;
        };
        if !is_plausible_celsius(temp) {
            continue;
        }
        let label = comp.label().trim().to_string();
        if label.is_empty() {
            continue;
        }
        let kind = classify_sensor_kind(&label);
        out.push(TemperatureSensor {
            id: format!("sysinfo:{idx}:{}", label.to_ascii_lowercase()),
            label,
            kind,
            celsius: temp,
            level: classify_thermal_level(kind, temp),
        });
    }

    out
}

/// Lit la température des disques locaux NVMe / SATA sous Windows via `IOCTL_STORAGE_QUERY_PROPERTY`
/// (`StorageDeviceTemperatureProperty = 50`) avec ouverture `dwDesiredAccess = 0` (sans droits admin).
#[cfg(windows)]
fn read_windows_disk_temperatures() -> Vec<TemperatureSensor> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const STORAGE_DEVICE_PROPERTY: u32 = 0;
    const STORAGE_DEVICE_TEMPERATURE_PROPERTY: u32 = 50;
    const PROPERTY_STANDARD_QUERY: u32 = 0;

    #[repr(C)]
    struct StoragePropertyQuery {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 4],
    }

    let mut sensors = Vec::new();

    for drive_idx in 0..8u32 {
        let path_str = format!("\\\\.\\PhysicalDrive{drive_idx}");
        let wide: Vec<u16> = OsStr::new(&path_str)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // SAFETY: `CreateFileW` avec `dwDesiredAccess = 0` ouvre uniquement pour requêtes de métadonnées
        // sans droits administrateur. Le handle est fermé avant la fin de l'itération.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            continue;
        }

        let query = StoragePropertyQuery {
            property_id: STORAGE_DEVICE_TEMPERATURE_PROPERTY,
            query_type: PROPERTY_STANDARD_QUERY,
            additional_parameters: [0; 4],
        };
        let mut out_buf = [0u8; 1024];
        let mut bytes_returned: u32 = 0;

        // SAFETY: `query` et `out_buf` sont des tampons valides de tailles exactes.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                (&raw const query).cast(),
                std::mem::size_of::<StoragePropertyQuery>() as u32,
                out_buf.as_mut_ptr().cast(),
                out_buf.len() as u32,
                &mut bytes_returned,
                std::ptr::null_mut(),
            )
        };

        // `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` :
        // offset 0: Version(u32), 4: Size(u32), 8: CriticalTemperature(i16), 10: WarningTemperature(i16),
        // 12: InfoCount(u16), 14: Reserved0([u8;2]), 16: Reserved1([u32;2]),
        // offset 24: TemperatureInfo[0] { Index(u16), Temperature(i16), OverThreshold(i16), ... }
        if ok != 0 && bytes_returned >= 32 {
            let info_count = u16::from_le_bytes([out_buf[12], out_buf[13]]);
            if info_count >= 1 {
                let temp_i16 = i16::from_le_bytes([out_buf[26], out_buf[27]]);
                let celsius = f32::from(temp_i16);
                if is_plausible_celsius(celsius) {
                    let model = query_storage_model_name(
                        handle,
                        IOCTL_STORAGE_QUERY_PROPERTY,
                        STORAGE_DEVICE_PROPERTY,
                    )
                    .unwrap_or_else(|| format!("Disque {drive_idx}"));
                    sensors.push(TemperatureSensor {
                        id: format!("win:disk:{drive_idx}"),
                        label: model,
                        kind: SensorKind::Disk,
                        celsius,
                        level: classify_thermal_level(SensorKind::Disk, celsius),
                    });
                }
            }
        }

        // SAFETY: `handle` est un handle valide ouvert ci-dessus.
        unsafe { CloseHandle(handle) };
    }

    sensors
}

#[cfg(windows)]
fn query_storage_model_name(
    handle: windows_sys::Win32::Foundation::HANDLE,
    ioctl: u32,
    property_id: u32,
) -> Option<String> {
    use windows_sys::Win32::System::IO::DeviceIoControl;

    #[repr(C)]
    struct Query {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 4],
    }

    let query = Query {
        property_id,
        query_type: 0,
        additional_parameters: [0; 4],
    };
    let mut buf = [0u8; 1024];
    let mut returned: u32 = 0;

    // SAFETY: tampons valides et bornés.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            ioctl,
            (&raw const query).cast(),
            std::mem::size_of::<Query>() as u32,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 || returned < 24 {
        return None;
    }
    // `STORAGE_DEVICE_DESCRIPTOR` : ProductIdOffset à l'offset 16 (u32)
    let product_offset = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]) as usize;
    if product_offset == 0 || product_offset >= returned as usize {
        return None;
    }
    let slice = &buf[product_offset..returned as usize];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let name = String::from_utf8_lossy(&slice[..end]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Lit la température des GPU NVIDIA sous Windows en chargeant dynamiquement `nvml.dll`
/// (bibliothèque officielle du pilote NVIDIA, sans pilote noyau tiers ni droits admin).
#[cfg(windows)]
fn read_windows_nvidia_gpu_temperatures() -> Vec<TemperatureSensor> {
    use std::ffi::{CStr, OsStr, c_char, c_uint, c_void};
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type NvmlReturn = u32;
    type NvmlDevice = *mut c_void;
    type FnInit = unsafe extern "C" fn() -> NvmlReturn;
    type FnShutdown = unsafe extern "C" fn() -> NvmlReturn;
    type FnGetCount = unsafe extern "C" fn(*mut c_uint) -> NvmlReturn;
    type FnGetHandle = unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> NvmlReturn;
    type FnGetName = unsafe extern "C" fn(NvmlDevice, *mut c_char, c_uint) -> NvmlReturn;
    type FnGetTemp = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;

    let dll_path = format!("{}\\nvml.dll", crate::actions::system_dir());
    let wide: Vec<u16> = OsStr::new(&dll_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: chemin absolu dans `System32`, bibliothèque libérée via `FreeLibrary` en fin de fonction.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        return Vec::new();
    }

    let mut sensors = Vec::new();

    // SAFETY: résolution des symboles C standard NVML et appels protégés par vérification de nullité.
    unsafe {
        let init: Option<FnInit> =
            GetProcAddress(module, c"nvmlInit_v2".as_ptr().cast()).map(|f| std::mem::transmute(f));
        let shutdown: Option<FnShutdown> =
            GetProcAddress(module, c"nvmlShutdown".as_ptr().cast()).map(|f| std::mem::transmute(f));
        let get_count: Option<FnGetCount> =
            GetProcAddress(module, c"nvmlDeviceGetCount_v2".as_ptr().cast())
                .map(|f| std::mem::transmute(f));
        let get_handle: Option<FnGetHandle> =
            GetProcAddress(module, c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast())
                .map(|f| std::mem::transmute(f));
        let get_name: Option<FnGetName> =
            GetProcAddress(module, c"nvmlDeviceGetName".as_ptr().cast())
                .map(|f| std::mem::transmute(f));
        let get_temp: Option<FnGetTemp> =
            GetProcAddress(module, c"nvmlDeviceGetTemperature".as_ptr().cast())
                .map(|f| std::mem::transmute(f));

        if let (
            Some(init),
            Some(shutdown),
            Some(get_count),
            Some(get_handle),
            Some(get_name),
            Some(get_temp),
        ) = (init, shutdown, get_count, get_handle, get_name, get_temp)
            && init() == 0
        {
            let mut count: c_uint = 0;
            if get_count(&mut count) == 0 {
                for idx in 0..count.min(8) {
                    let mut handle: NvmlDevice = std::ptr::null_mut();
                    if get_handle(idx, &mut handle) != 0 || handle.is_null() {
                        continue;
                    }
                    let mut temp: c_uint = 0;
                    // NVML_TEMPERATURE_GPU = 0
                    if get_temp(handle, 0, &mut temp) != 0 {
                        continue;
                    }
                    let celsius = temp as f32;
                    if !is_plausible_celsius(celsius) {
                        continue;
                    }
                    let mut name_buf = [0 as c_char; 96];
                    let label =
                        if get_name(handle, name_buf.as_mut_ptr(), name_buf.len() as u32) == 0 {
                            CStr::from_ptr(name_buf.as_ptr())
                                .to_string_lossy()
                                .trim()
                                .to_string()
                        } else {
                            format!("GPU NVIDIA {idx}")
                        };
                    sensors.push(TemperatureSensor {
                        id: format!("win:nvml:{idx}"),
                        label,
                        kind: SensorKind::Gpu,
                        celsius,
                        level: classify_thermal_level(SensorKind::Gpu, celsius),
                    });
                }
            }
            let _ = shutdown();
        }
        FreeLibrary(module);
    }

    sensors
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeProvider(Vec<TemperatureSensor>);
    impl TemperatureProvider for FakeProvider {
        fn read_sensors(&self) -> Vec<TemperatureSensor> {
            self.0.clone()
        }
    }

    #[test]
    fn classifies_levels_filters_invalid_values_and_sorts_by_component_kind() {
        let provider = FakeProvider(vec![
            TemperatureSensor {
                id: "disk:0".into(),
                label: "NVMe SSD".into(),
                kind: SensorKind::Disk,
                celsius: 54.24,
                level: ThermalLevel::Normal,
            },
            TemperatureSensor {
                id: "gpu:0".into(),
                label: "RTX 4070".into(),
                kind: SensorKind::Gpu,
                celsius: 86.0,
                level: ThermalLevel::Normal,
            },
            TemperatureSensor {
                id: "cpu:0".into(),
                label: "CPU Die".into(),
                kind: SensorKind::Cpu,
                celsius: 62.36,
                level: ThermalLevel::Normal,
            },
            TemperatureSensor {
                id: "broken".into(),
                label: "Broken".into(),
                kind: SensorKind::Other,
                celsius: f32::NAN,
                level: ThermalLevel::Normal,
            },
            TemperatureSensor {
                id: "zero".into(),
                label: "Zero".into(),
                kind: SensorKind::Other,
                celsius: 0.0,
                level: ThermalLevel::Normal,
            },
        ]);

        let report = build_temperatures_report(&provider, 1_700_000_000_000);
        assert_eq!(report.sensors.len(), 3);
        assert_eq!(report.sensors[0].kind, SensorKind::Cpu);
        assert_eq!(report.sensors[0].celsius, 62.4);
        assert_eq!(report.sensors[0].level, ThermalLevel::Normal);

        assert_eq!(report.sensors[1].kind, SensorKind::Gpu);
        assert_eq!(report.sensors[1].level, ThermalLevel::Critical);

        assert_eq!(report.sensors[2].kind, SensorKind::Disk);
        assert_eq!(report.sensors[2].celsius, 54.2);
        assert_eq!(report.sensors[2].level, ThermalLevel::Warm);
        assert!(report.note.is_none());
    }

    #[test]
    fn a_mac_shows_its_hottest_value_per_component_and_drops_unconnected_sensors() {
        let sensor = |label: &str, celsius: f32| {
            let kind = classify_sensor_kind(label);
            TemperatureSensor {
                id: label.into(),
                label: label.into(),
                kind,
                celsius,
                level: classify_thermal_level(kind, celsius),
            }
        };
        let mut sensors = vec![
            sensor("PMU tdie1", 66.8),
            sensor("PMU tdie2", 74.7),
            sensor("NAND CH0 temp", 43.0),
            sensor("gas gauge battery", 29.3),
            sensor("PMU tdev1", -1.5),
            sensor("PMU tdev2", 49.9),
        ];
        let lines = |list: &[TemperatureSensor]| {
            list.iter()
                .map(|s| (s.label.clone(), s.celsius, s.level))
                .collect::<Vec<_>>()
        };
        let (summary, details) = summarize_mac_sensors(sensors.clone());
        assert_eq!(
            lines(&summary),
            [
                ("Puce".to_string(), 74.7, ThermalLevel::Warm),
                ("Disque".to_string(), 43.0, ThermalLevel::Normal),
                ("Batterie".to_string(), 29.3, ThermalLevel::Normal),
            ]
        );
        assert_eq!(details.len(), 5);

        // Mac Intel avec une carte graphique : elle a sa propre ligne.
        sensors.push(sensor("GPU", 60.0));
        let (summary, _) = summarize_mac_sensors(sensors);
        assert_eq!(summary[0].label, "Processeur");
        assert_eq!(summary[1].label, "Carte graphique");

        // Aucun composant reconnu : les capteurs restent affichés tels quels.
        let (summary, details) = summarize_mac_sensors(vec![sensor("PMU tdev2", 49.9)]);
        assert_eq!((summary.len(), details.len()), (1, 0));
    }

    #[test]
    fn explains_when_no_sensors_are_available_without_inventing_values() {
        let report = build_temperatures_report(&FakeProvider(Vec::new()), 1);
        assert!(report.sensors.is_empty());
        assert!(report.note.is_some());
    }

    #[test]
    fn classifies_common_windows_and_macos_sensor_labels() {
        assert_eq!(classify_sensor_kind("PMU tdie1"), SensorKind::Cpu);
        assert_eq!(classify_sensor_kind("Apple M3 GPU"), SensorKind::Gpu);
        assert_eq!(classify_sensor_kind("NAND CH0 temp"), SensorKind::Disk);
        assert_eq!(
            classify_sensor_kind("Battery Gas Gauge"),
            SensorKind::Battery
        );
        assert_eq!(classify_sensor_kind("PCH Ambient"), SensorKind::Motherboard);
    }
}
