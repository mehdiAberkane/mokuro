use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;

use crate::fs_guard::{MAX_MANIFEST_READ_BYTES, read_bounded_string};
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, decode_xml_entities,
    extract_drive, normalize_path,
};
use crate::scanners::steam::unix_secs_to_iso_date;

/// Retourne la date de modification d'un chemin au format `YYYY-MM-DD`.
fn path_mtime_iso(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let secs = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
    unix_secs_to_iso_date(secs)
}

/// Scanne un dossier `scoop/apps` (utilisateur ou global) via `current/manifest.json`.
pub fn scan_scoop_apps_dir(apps_dir: &Path) -> Vec<InstalledItem> {
    let Ok(entries) = fs::read_dir(apps_dir) else {
        return Vec::new();
    };

    let mut items = Vec::new();

    for entry in entries.flatten() {
        let app_dir = entry.path();
        if !app_dir.is_dir() {
            continue;
        }
        let Some(folder_name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if folder_name.eq_ignore_ascii_case("scoop") {
            continue;
        }

        let current_dir = app_dir.join("current");
        let target_dir = if current_dir.is_dir() {
            current_dir
        } else {
            app_dir.clone()
        };

        let manifest_path = target_dir.join("manifest.json");
        let manifest_json: Option<Value> =
            read_bounded_string(&manifest_path, MAX_MANIFEST_READ_BYTES)
                .and_then(|raw| serde_json::from_str(&raw).ok());

        let version = manifest_json
            .as_ref()
            .and_then(|v| v.get("version"))
            .and_then(Value::as_str)
            .and_then(|s| clean_opt_string(Some(s)));

        let publisher = manifest_json
            .as_ref()
            .and_then(|v| v.get("homepage"))
            .and_then(Value::as_str)
            .and_then(extract_domain_label)
            .or_else(|| Some("Scoop".to_string()));

        let install_location = target_dir.to_str().and_then(normalize_path);
        let drive = install_location.as_deref().and_then(extract_drive);

        items.push(InstalledItem {
            id: format!("scoop:{}", folder_name.to_ascii_lowercase()),
            name: folder_name.clone(),
            kind: ItemKind::Program,
            source: ItemSource::Scoop,
            publisher,
            version,
            install_location,
            drive,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: path_mtime_iso(&manifest_path).or_else(|| path_mtime_iso(&target_dir)),
            version_date: None,
            last_used_at: None,
            uninstall_string: Some(format!("scoop uninstall {folder_name}")),
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        });
    }

    items
}

fn extract_domain_label(url: &str) -> Option<String> {
    let without_scheme = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let host = without_scheme.split('/').next()?.trim();
    let host = host.strip_prefix("www.").unwrap_or(host);
    clean_opt_string(Some(host))
}

/// Extrait la valeur d'une balise XML simple (ex. `<version>1.2.3</version>`).
fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let rest = &xml[start..];
    let end = rest.find(&close)?;
    let decoded = decode_xml_entities(&rest[..end]);
    clean_opt_string(Some(&decoded))
}

/// Scanne un dossier `chocolatey/lib` via les fichiers `.nuspec`.
pub fn scan_chocolatey_lib_dir(lib_dir: &Path) -> Vec<InstalledItem> {
    let Ok(entries) = fs::read_dir(lib_dir) else {
        return Vec::new();
    };

    let mut items = Vec::new();

    for entry in entries.flatten() {
        let pkg_dir = entry.path();
        if !pkg_dir.is_dir() {
            continue;
        }
        let Some(folder_name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };

        let lower_folder = folder_name.to_ascii_lowercase();
        if lower_folder == "chocolatey"
            || lower_folder.ends_with(".install")
            || lower_folder.ends_with(".portable")
            || lower_folder.starts_with("kb")
        {
            continue;
        }

        let nuspec_path = fs::read_dir(&pkg_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("nuspec"))
            });

        let nuspec_content = nuspec_path
            .as_deref()
            .and_then(|p| read_bounded_string(p, MAX_MANIFEST_READ_BYTES));

        let name = nuspec_content
            .as_deref()
            .and_then(|xml| extract_xml_tag(xml, "title").or_else(|| extract_xml_tag(xml, "id")))
            .unwrap_or_else(|| folder_name.clone());

        let version = nuspec_content
            .as_deref()
            .and_then(|xml| extract_xml_tag(xml, "version"));

        let publisher = nuspec_content
            .as_deref()
            .and_then(|xml| extract_xml_tag(xml, "authors"))
            .or_else(|| Some("Chocolatey".to_string()));

        let install_location = pkg_dir.to_str().and_then(normalize_path);
        let drive = install_location.as_deref().and_then(extract_drive);

        items.push(InstalledItem {
            id: format!("choco:{lower_folder}"),
            name,
            kind: ItemKind::Program,
            source: ItemSource::Chocolatey,
            publisher,
            version,
            install_location,
            drive,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: nuspec_path
                .as_deref()
                .and_then(path_mtime_iso)
                .or_else(|| path_mtime_iso(&pkg_dir)),
            version_date: None,
            last_used_at: None,
            uninstall_string: Some(format!("choco uninstall {folder_name}")),
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        });
    }

    items
}

/// Scanne les binaires installés par Cargo via `<cargo_home>/.crates2.json`.
pub fn scan_cargo_home(cargo_home: &Path) -> Vec<InstalledItem> {
    let crates_file = cargo_home.join(".crates2.json");
    let Some(content) = read_bounded_string(&crates_file, MAX_MANIFEST_READ_BYTES) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };
    let Some(installs) = json.get("installs").and_then(Value::as_object) else {
        return Vec::new();
    };

    let bin_dir = cargo_home.join("bin");
    let bin_dir_str = bin_dir.to_str().and_then(normalize_path);
    let drive = bin_dir_str.as_deref().and_then(extract_drive);

    let mut items = Vec::new();

    for (key, meta) in installs {
        // Format Cargo : "<name> <version> (<source>)"
        let mut parts = key.split_whitespace();
        let Some(crate_name) = parts.next() else {
            continue;
        };
        let version = parts.next().map(ToString::to_string);

        let bins: Vec<String> = meta
            .get("bins")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let mut total_size: u64 = 0;
        let mut latest_mtime: Option<String> = None;

        for bin in &bins {
            let bin_path = bin_dir.join(bin);
            if let Ok(file_meta) = fs::metadata(&bin_path) {
                total_size = total_size.saturating_add(file_meta.len());
                if latest_mtime.is_none() {
                    latest_mtime = path_mtime_iso(&bin_path);
                }
            }
        }

        let (size_bytes, size_source) = if total_size > 0 {
            (Some(total_size), SizeSource::DiskExact)
        } else {
            (None, SizeSource::Unknown)
        };

        items.push(InstalledItem {
            id: format!("cargo:{}", crate_name.to_ascii_lowercase()),
            name: crate_name.to_string(),
            kind: ItemKind::Program,
            source: ItemSource::Cargo,
            publisher: Some("Cargo (Rust)".to_string()),
            version,
            install_location: bin_dir_str.clone(),
            drive: drive.clone(),
            size_bytes,
            size_source,
            install_date: latest_mtime.or_else(|| path_mtime_iso(&crates_file)),
            version_date: None,
            last_used_at: None,
            uninstall_string: Some(format!("cargo uninstall {crate_name}")),
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        });
    }

    items
}

/// Scanne les gestionnaires CLI standards présents sur la machine (Scoop, Chocolatey, Cargo).
pub fn scan_cli_managers() -> Vec<InstalledItem> {
    let mut results = Vec::new();
    let mut seen_ids = HashSet::new();

    let mut extend_unique = |batch: Vec<InstalledItem>| {
        for item in batch {
            if seen_ids.insert(item.id.clone()) {
                results.push(item);
            }
        }
    };

    // Scoop (utilisateur + global)
    let mut scoop_roots: Vec<PathBuf> = Vec::new();
    if let Ok(scoop_env) = env::var("SCOOP") {
        scoop_roots.push(PathBuf::from(scoop_env).join("apps"));
    } else if let Ok(profile) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        scoop_roots.push(PathBuf::from(profile).join("scoop").join("apps"));
    }
    if let Ok(scoop_global) = env::var("SCOOP_GLOBAL") {
        scoop_roots.push(PathBuf::from(scoop_global).join("apps"));
    } else {
        scoop_roots.push(PathBuf::from("C:\\ProgramData\\scoop\\apps"));
    }
    for root in scoop_roots {
        if root.is_dir() {
            extend_unique(scan_scoop_apps_dir(&root));
        }
    }

    // Chocolatey
    let choco_lib = env::var("ChocolateyInstall")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("C:\\ProgramData\\chocolatey"))
        .join("lib");
    if choco_lib.is_dir() {
        extend_unique(scan_chocolatey_lib_dir(&choco_lib));
    }

    // Cargo
    let cargo_home = env::var("CARGO_HOME").map(PathBuf::from).or_else(|_| {
        env::var("USERPROFILE")
            .or_else(|_| env::var("HOME"))
            .map(|p| PathBuf::from(p).join(".cargo"))
    });
    if let Ok(home) = cargo_home
        && home.is_dir()
    {
        extend_unique(scan_cargo_home(&home));
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_xml_tags_and_domains() {
        let xml = "<package><metadata><id>ripgrep</id><title>ripgrep</title><version>14.1.1</version><authors>Andrew Gallant</authors></metadata></package>";
        assert_eq!(extract_xml_tag(xml, "title").as_deref(), Some("ripgrep"));
        assert_eq!(extract_xml_tag(xml, "version").as_deref(), Some("14.1.1"));
        assert_eq!(
            extract_xml_tag(xml, "authors").as_deref(),
            Some("Andrew Gallant")
        );
        assert_eq!(
            extract_domain_label("https://www.example.org/project").as_deref(),
            Some("example.org")
        );
    }
}
