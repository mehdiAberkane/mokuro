//! Scanner natif des applications Microsoft Store (UWP / AppX / MSIX) sous Windows.
//!
//! Lit directement le dépôt AppModel de l'utilisateur courant dans le Registre Windows
//! (`HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages`)
//! et enrichit les métadonnées depuis `AppxManifest.xml` sans jamais invoquer de shell externe.

#[cfg(windows)]
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::fs_guard::{MAX_MANIFEST_READ_BYTES, read_bounded_string, trusted_local_path};
#[cfg(windows)]
use crate::models::compare_version_numbers;
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, decode_xml_entities,
    extract_drive, normalize_path,
};
use crate::scanners::steam::unix_secs_to_iso_date;

/// Entrée brute AppX/MSIX issue du Registre Windows (ou d'une fixture de test).
#[derive(Debug, Clone)]
pub struct RawAppxPackage {
    pub package_full_name: String,
    pub display_name: Option<String>,
    pub package_root_folder: Option<String>,
}

/// Préfixes de paquets système / runtimes Windows à exclure pour ne garder que les applications utiles.
const IGNORED_PACKAGE_PREFIXES: &[&str] = &[
    "microsoft.vclibs",
    "microsoft.net.",
    "microsoft.ui.xaml",
    "microsoft.windowsappruntime",
    "microsoft.directx",
    "microsoft.services.store",
    "microsoft.advertising",
    "microsoft.aad.",
    "microsoft.accountscontrol",
    "microsoft.asynctextservice",
    "microsoft.bioenrollment",
    "microsoft.creddialoghost",
    "microsoft.ecapp",
    "microsoft.lockapp",
    "microsoft.win32webviewhost",
    "microsoft.xboxgamecallableui",
    "microsoft.xboxidentityprovider",
    "microsoft.xboxspeechtotextoverlay",
    "microsoft.gamingservices",
    "microsoft.storepurchaseapp",
    "microsoft.desktopappinstaller",
    "microsoft.heifimageextension",
    "microsoft.hevcvideoextension",
    "microsoft.vp9videoextensions",
    "microsoft.webmediaextensions",
    "microsoft.webpimageextension",
    "microsoft.rawimageextension",
    "microsoft.av1videoextension",
    "microsoft.mpeg2videoextension",
    "microsoft.languageexperiencepack",
    "microsoftwindows.",
    "windows.",
    "1527c705-839a-4832-9118-54d4bd6a0c89",
    "c5e2524a-ea46-4f67-841f-6a9465d9d515",
    "e2a4f912-2574-4a75-9bb0-0d023378592b",
    "f46d4000-fd22-4db4-ac8e-4e1ddde828fe",
];

/// Préfixe interne stocké dans `InstalledItem.uninstall_string` pour les paquets Microsoft Store.
pub const APPX_UNINSTALL_PREFIX: &str = "appx:";

/// Paquets Microsoft Store système critiques qui ne doivent pas être proposés à la désinstallation.
const PROTECTED_UNINSTALL_PACKAGE_PREFIXES: &[&str] = &[
    "microsoft.windowsstore",
    "microsoft.sechealthui",
    "microsoft.windows.sechealthui",
    "microsoft.windows.startmenuexperiencehost",
    "microsoft.windows.shellexperiencehost",
    "microsoft.windows.search",
    "microsoft.windows.cloudexperiencehost",
    "microsoft.windows.oobenetwork",
    "microsoft.desktopappinstaller",
    "microsoft.storepurchaseapp",
];

fn is_system_or_framework_package(pkg_name_lower: &str) -> bool {
    if IGNORED_PACKAGE_PREFIXES
        .iter()
        .any(|prefix| pkg_name_lower.starts_with(prefix))
    {
        return true;
    }

    pkg_name_lower.contains("languageexperiencepack")
        || pkg_name_lower.ends_with(".runtime")
        || pkg_name_lower.ends_with(".framework")
        || pkg_name_lower.contains("webviewruntime")
        || pkg_name_lower.contains("shellhost")
}

/// Vrai si le paquet AppX est un composant système/framework ou critique (désinstallation refusée).
pub fn is_protected_appx_package(pkg_name_lower: &str) -> bool {
    is_system_or_framework_package(pkg_name_lower)
        || PROTECTED_UNINSTALL_PACKAGE_PREFIXES
            .iter()
            .any(|prefix| pkg_name_lower.starts_with(prefix))
}

/// Valide strictement un `PackageFullName` Windows
/// (`<Name>_<Major.Minor.Build.Rev>_<Arch>_<ResourceId>_<PublisherId>`).
/// Refuse tout caractère de contrôle, espace, séparateur de chemin ou motif d'injection.
pub fn is_valid_appx_package_full_name(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 255 || s.contains("..") {
        return false;
    }
    let parts: Vec<&str> = s.split('_').collect();
    if parts.len() != 5 {
        return false;
    }
    let [name, version, arch, resource_id, publisher_id] =
        [parts[0], parts[1], parts[2], parts[3], parts[4]];

    let name_ok = !name.is_empty()
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');

    let ver_parts: Vec<&str> = version.split('.').collect();
    let version_ok = ver_parts.len() == 4
        && ver_parts.iter().all(|seg| {
            !seg.is_empty() && seg.len() <= 5 && seg.bytes().all(|b| b.is_ascii_digit())
        });

    let arch_ok = matches!(
        arch.to_ascii_lowercase().as_str(),
        "x86" | "x64" | "arm" | "arm64" | "neutral"
    );

    let resource_ok = resource_id.len() <= 30
        && resource_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'~');

    let publisher_ok = (6..=20).contains(&publisher_id.len())
        && publisher_id.bytes().all(|b| b.is_ascii_alphanumeric());

    name_ok && version_ok && arch_ok && resource_ok && publisher_ok
}

/// Extrait `(package_name, version)` depuis un `PackageFullName` Windows
/// (`<Name>_<Version>_<Arch>_<ResourceId>_<PublisherId>`).
pub fn parse_package_full_name(full_name: &str) -> Option<(String, Option<String>)> {
    let mut parts = full_name.trim().split('_');
    let name = clean_opt_string(parts.next())?;
    let version = parts
        .next()
        .and_then(|v| clean_opt_string(Some(v)))
        .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()));
    Some((name, version))
}

fn is_unresolved_resource_string(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.starts_with("@{") || lower.starts_with("ms-resource:") || lower.starts_with("ms-appx:")
}

/// Transforme un nom technique de package AppX (ex. `SpotifyAB.SpotifyMusic` ou `Microsoft.WindowsTerminal`)
/// en libellé lisible lorsque le manifeste ne contient qu'une clé `ms-resource:`.
pub fn humanize_package_name(pkg_name: &str) -> String {
    let tail = pkg_name
        .rsplit('.')
        .next()
        .filter(|s| s.len() >= 3)
        .unwrap_or(pkg_name);

    let mut out = String::with_capacity(tail.len() + 4);
    let mut prev_lower = false;
    for ch in tail.chars() {
        if ch == '_' || ch == '-' {
            out.push(' ');
            prev_lower = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower {
            out.push(' ');
        }
        out.push(ch);
        prev_lower = ch.is_ascii_lowercase();
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_xml_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let rest = &xml[start..];
    let end = rest.find(&close)?;
    let decoded = decode_xml_entities(&rest[..end]);
    clean_opt_string(Some(&decoded))
}

fn extract_xml_attr_anywhere(xml: &str, attr: &str) -> Option<String> {
    let pattern = format!("{attr}=\"");
    let start = xml.find(&pattern)? + pattern.len();
    let rest = &xml[start..];
    let end = rest.find('"')?;
    let decoded = decode_xml_entities(&rest[..end]);
    clean_opt_string(Some(&decoded))
}

/// Résout un chemin de logo déclaré dans `AppxManifest.xml` (ex. `Assets\Logo.png`),
/// en tenant compte des qualifiers de densité Windows (`.scale-200.png`, `.scale-100.png`, etc.).
pub fn resolve_appx_logo_file(root_dir: &Path, rel_logo: &str) -> Option<String> {
    let cleaned = rel_logo.trim().replace('/', "\\");
    if cleaned.is_empty() || cleaned.contains("..") {
        return None;
    }

    let direct = root_dir.join(&cleaned);
    if direct.is_file() {
        return direct.to_str().and_then(normalize_path);
    }

    let rel_path = Path::new(&cleaned);
    let parent = rel_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = rel_path.file_stem()?.to_str()?;
    let ext = rel_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png");

    let qualifiers = [
        "scale-200",
        "scale-150",
        "scale-125",
        "scale-100",
        "targetsize-48_altform-unplated",
        "targetsize-48",
        "targetsize-32",
    ];

    for qualifier in qualifiers {
        let candidate = root_dir
            .join(parent)
            .join(format!("{stem}.{qualifier}.{ext}"));
        if candidate.is_file() {
            return candidate.to_str().and_then(normalize_path);
        }
    }

    None
}

fn path_mtime_iso(path: &Path) -> Option<String> {
    let secs = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs();
    unix_secs_to_iso_date(secs)
}

#[derive(Default)]
struct AppxManifestMeta {
    is_framework_or_resource: bool,
    display_name: Option<String>,
    publisher: Option<String>,
    logo_rel: Option<String>,
}

fn read_appx_manifest_meta(root_dir: &Path) -> AppxManifestMeta {
    let manifest_path = root_dir.join("AppxManifest.xml");
    let Some(xml) = read_bounded_string(&manifest_path, MAX_MANIFEST_READ_BYTES) else {
        return AppxManifestMeta::default();
    };

    let lower = xml.to_ascii_lowercase();
    let is_framework = lower.contains("<framework>true</framework>")
        || lower.contains("<resourcepackage>true</resourcepackage>");

    let display_name =
        extract_xml_tag_text(&xml, "DisplayName").filter(|s| !is_unresolved_resource_string(s));
    let publisher = extract_xml_tag_text(&xml, "PublisherDisplayName")
        .filter(|s| !is_unresolved_resource_string(s));

    let logo_rel = extract_xml_attr_anywhere(&xml, "Square44x44Logo")
        .or_else(|| extract_xml_attr_anywhere(&xml, "Square150x150Logo"))
        .or_else(|| extract_xml_tag_text(&xml, "Logo"));

    AppxManifestMeta {
        is_framework_or_resource: is_framework,
        display_name,
        publisher,
        logo_rel,
    }
}

/// Parse une entrée AppX/MSIX en `InstalledItem` (filtre frameworks, ressources et composants système).
pub fn parse_appx_package(raw: RawAppxPackage) -> Option<InstalledItem> {
    let (pkg_name, version) = parse_package_full_name(&raw.package_full_name)?;
    let pkg_name_lower = pkg_name.to_ascii_lowercase();

    if is_system_or_framework_package(&pkg_name_lower) {
        return None;
    }

    let root_path = raw
        .package_root_folder
        .as_deref()
        .and_then(trusted_local_path);
    let install_location = root_path
        .as_deref()
        .and_then(|p| p.to_str())
        .and_then(normalize_path);

    let manifest = root_path
        .as_deref()
        .map(read_appx_manifest_meta)
        .unwrap_or_default();

    if manifest.is_framework_or_resource {
        return None;
    }

    let reg_display_name =
        clean_opt_string(raw.display_name.as_deref()).filter(|s| !is_unresolved_resource_string(s));

    let name = manifest
        .display_name
        .or(reg_display_name)
        .unwrap_or_else(|| humanize_package_name(&pkg_name));

    let publisher = manifest.publisher.or_else(|| {
        pkg_name
            .split('.')
            .next()
            .and_then(|p| clean_opt_string(Some(p)))
    });

    let is_game = root_path.as_deref().is_some_and(|root| {
        root.join("MicrosoftGame.config").is_file()
            || root.join("Content").join("MicrosoftGame.config").is_file()
    });

    let display_icon = root_path
        .as_deref()
        .zip(manifest.logo_rel.as_deref())
        .and_then(|(root, rel)| resolve_appx_logo_file(root, rel));

    let drive = install_location.as_deref().and_then(extract_drive);
    let install_date = root_path
        .as_deref()
        .and_then(|p| path_mtime_iso(&p.join("AppxManifest.xml")).or_else(|| path_mtime_iso(p)));

    let trimmed_full_name = raw.package_full_name.trim();
    let uninstall_string = if is_valid_appx_package_full_name(trimmed_full_name)
        && !is_protected_appx_package(&pkg_name_lower)
    {
        Some(format!("{APPX_UNINSTALL_PREFIX}{trimmed_full_name}"))
    } else {
        None
    };

    Some(InstalledItem {
        id: format!("msstore:{pkg_name_lower}"),
        name,
        kind: if is_game {
            ItemKind::Game
        } else {
            ItemKind::Program
        },
        source: ItemSource::MsStore,
        publisher,
        version,
        install_location,
        drive,
        size_bytes: None,
        size_source: SizeSource::Unknown,
        install_date,
        version_date: None,
        last_used_at: None,
        uninstall_string,
        display_icon,
        icon_cache_path: None,
        steam_app_id: None,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

/// Scanne les applications Microsoft Store (AppX/MSIX) installées pour l'utilisateur courant.
#[cfg(windows)]
pub fn scan_ms_store_apps() -> Vec<InstalledItem> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(packages_key) = hkcu.open_subkey_with_flags(
        "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages",
        KEY_READ,
    ) else {
        return Vec::new();
    };

    let mut by_id: HashMap<String, InstalledItem> = HashMap::new();

    for full_name in packages_key.enum_keys().flatten() {
        let Ok(sub) = packages_key.open_subkey_with_flags(&full_name, KEY_READ) else {
            continue;
        };

        let raw = RawAppxPackage {
            package_full_name: full_name,
            display_name: sub.get_value::<String, _>("DisplayName").ok(),
            package_root_folder: sub.get_value::<String, _>("PackageRootFolder").ok(),
        };

        if let Some(item) = parse_appx_package(raw) {
            let replace = match by_id.get(&item.id) {
                None => true,
                Some(existing) => {
                    compare_version_numbers(item.version.as_deref(), existing.version.as_deref())
                        .is_gt()
                }
            };
            if replace {
                by_id.insert(item.id.clone(), item);
            }
        }
    }

    by_id.into_values().collect()
}

#[cfg(not(windows))]
pub fn scan_ms_store_apps() -> Vec<InstalledItem> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn parses_full_name_humanizes_and_filters_frameworks() {
        assert_eq!(
            parse_package_full_name("SpotifyAB.SpotifyMusic_1.240.599.0_x86__zpdnekdrzrea0"),
            Some((
                "SpotifyAB.SpotifyMusic".to_string(),
                Some("1.240.599.0".to_string())
            ))
        );
        assert_eq!(
            humanize_package_name("Microsoft.WindowsTerminal"),
            "Windows Terminal"
        );

        let framework = parse_appx_package(RawAppxPackage {
            package_full_name: "Microsoft.VCLibs.140.00_14.0.33519.0_x64__8wekyb3d8bbwe"
                .to_string(),
            display_name: Some("Microsoft VCLibs".to_string()),
            package_root_folder: None,
        });
        assert!(framework.is_none());
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "chemins Windows (AppX)")]
    fn enriches_ms_store_app_from_appx_manifest_and_resolves_scaled_logo() {
        let temp = std::env::temp_dir().join(format!(
            "mokuro_msstore_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let assets = temp.join("Assets");
        fs::create_dir_all(&assets).unwrap();
        let scaled_logo = assets.join("AppLogo.scale-200.png");
        fs::write(&scaled_logo, [0x89, b'P', b'N', b'G']).unwrap();

        let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<Package>
  <Properties>
    <DisplayName>Synth Notes</DisplayName>
    <PublisherDisplayName>Synth Studio</PublisherDisplayName>
    <Logo>Assets\AppLogo.png</Logo>
  </Properties>
</Package>"#;
        fs::write(temp.join("AppxManifest.xml"), manifest).unwrap();

        let item = parse_appx_package(RawAppxPackage {
            package_full_name: "SynthStudio.SynthNotes_2.4.1.0_x64__abc123".to_string(),
            display_name: Some(
                "@{SynthStudio.SynthNotes_2.4.1.0?ms-resource://DisplayName}".to_string(),
            ),
            package_root_folder: Some(temp.to_string_lossy().to_string()),
        })
        .expect("valid ms store app");

        assert_eq!(item.id, "msstore:synthstudio.synthnotes");
        assert_eq!(item.name, "Synth Notes");
        assert_eq!(item.publisher.as_deref(), Some("Synth Studio"));
        assert_eq!(item.version.as_deref(), Some("2.4.1.0"));
        assert_eq!(item.source, ItemSource::MsStore);
        assert_eq!(item.kind, ItemKind::Program);
        assert_eq!(
            item.uninstall_string.as_deref(),
            Some("appx:SynthStudio.SynthNotes_2.4.1.0_x64__abc123")
        );
        assert!(
            item.display_icon
                .as_deref()
                .unwrap_or_default()
                .ends_with("AppLogo.scale-200.png")
        );

        // Vérifier le rejet d'un manifeste marqué Framework=true
        let fw_manifest = "<Package><Properties><Framework>true</Framework></Properties></Package>";
        fs::write(temp.join("AppxManifest.xml"), fw_manifest).unwrap();
        let skipped = parse_appx_package(RawAppxPackage {
            package_full_name: "Vendor.CustomLib_1.0.0.0_x64__abc123".to_string(),
            display_name: Some("Custom Lib".to_string()),
            package_root_folder: Some(temp.to_string_lossy().to_string()),
        });
        assert!(skipped.is_none());

        let _ = fs::remove_dir_all(&temp);
    }

    #[test]
    fn validates_package_full_name_and_protects_store_core_packages() {
        assert!(is_valid_appx_package_full_name(
            "NousResearchInc.HermesAgent_2026.8340.2061.0_x64__sznbd6dv1j3v4"
        ));
        assert!(is_valid_appx_package_full_name(
            "SpotifyAB.SpotifyMusic_1.240.599.0_x86_fr-fr_zpdnekdrzrea0"
        ));
        // Entrées malformées ou dangereuses
        assert!(!is_valid_appx_package_full_name(""));
        assert!(!is_valid_appx_package_full_name("App_1.0_x64__abc123"));
        assert!(!is_valid_appx_package_full_name(
            "App_1.0.0.0_mips__abc1234567890"
        ));
        assert!(!is_valid_appx_package_full_name(
            "App;calc_1.0.0.0_x64__abc1234567890"
        ));
        assert!(!is_valid_appx_package_full_name(
            "../App_1.0.0.0_x64__abc1234567890"
        ));

        // Microsoft Store lui-même ne reçoit jamais de commande de désinstallation
        let store = parse_appx_package(RawAppxPackage {
            package_full_name: "Microsoft.WindowsStore_22408.1401.1.0_x64__8wekyb3d8bbwe"
                .to_string(),
            display_name: Some("Microsoft Store".to_string()),
            package_root_folder: None,
        })
        .expect("store app listed");
        assert!(store.uninstall_string.is_none());
    }
}
