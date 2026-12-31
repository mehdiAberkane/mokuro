use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::fs_guard::{
    MAX_MANIFEST_READ_BYTES, read_bounded_string, safe_join_relative, trusted_local_path,
};
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, clean_opt_string, extract_drive,
    normalize_path,
};

/// AppID interne de Steamworks Common Redistributables (composant runtime, pas un jeu).
const STEAMWORKS_REDIST_APP_ID: u32 = 228_980;

/// Convertit un timestamp Unix (en secondes UTC) en date ISO `YYYY-MM-DD` (algorithme civil Hinnant).
pub fn unix_secs_to_iso_date(secs: u64) -> Option<String> {
    if secs == 0 {
        return None;
    }
    let days = i64::try_from(secs / 86_400).ok()?;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    if !(1990..=2100).contains(&year) {
        return None;
    }

    Some(format!("{year:04}-{m:02}-{d:02}"))
}

/// Décode les séquences échappées d'une chaîne VDF (`\\`, `\"`, `\t`, `\n`).
fn unescape_vdf(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Extrait les deux premiers tokens entre guillemets sur une ligne VDF/ACF : `"key" "value"`.
fn parse_vdf_kv_line(line: &str) -> Option<(String, String)> {
    let mut tokens = Vec::with_capacity(2);
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'/') {
            break;
        }
        if c == '"' {
            let mut buf = String::new();
            let mut escaped = false;
            for next in chars.by_ref() {
                if escaped {
                    buf.push('\\');
                    buf.push(next);
                    escaped = false;
                } else if next == '\\' {
                    escaped = true;
                } else if next == '"' {
                    break;
                } else {
                    buf.push(next);
                }
            }
            tokens.push(unescape_vdf(&buf));
            if tokens.len() == 2 {
                break;
            }
        }
    }

    if tokens.len() == 2 {
        let value = tokens.pop()?;
        let key = tokens.pop()?;
        Some((key, value))
    } else {
        None
    }
}

/// Parse le contenu de `libraryfolders.vdf` (format moderne avec `"path"` et ancien format `"1" "D:\\..."`).
pub fn parse_library_folders_vdf(content: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    for line in content.lines() {
        if let Some((key, value)) = parse_vdf_kv_line(line) {
            let is_modern_path = key.eq_ignore_ascii_case("path");
            let is_legacy_numeric_path = !key.is_empty()
                && key.bytes().all(|b| b.is_ascii_digit())
                && extract_drive(&value).is_some();

            if (is_modern_path || is_legacy_numeric_path)
                && let Some(norm) = normalize_path(&value)
            {
                let lower = norm.to_ascii_lowercase();
                if seen.insert(lower) {
                    paths.push(norm);
                }
            }
        }
    }

    paths
}

/// Parse un fichier `appmanifest_<appid>.acf` dans un dossier `steamapps` donné.
pub fn parse_app_manifest_acf(content: &str, steamapps_dir: &Path) -> Option<InstalledItem> {
    let mut app_id: Option<u32> = None;
    let mut name: Option<String> = None;
    let mut install_dir: Option<String> = None;
    let mut size_on_disk: Option<u64> = None;
    let mut last_updated: Option<u64> = None;
    let mut last_played: Option<u64> = None;
    let mut build_id: Option<String> = None;

    // On suit la profondeur des accolades pour ne lire que les clés top-level de AppState (profondeur 1)
    let mut brace_depth: usize = 0;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed == "{" {
            brace_depth += 1;
            continue;
        }
        if trimmed == "}" {
            brace_depth = brace_depth.saturating_sub(1);
            continue;
        }

        if brace_depth == 1
            && let Some((key, value)) = parse_vdf_kv_line(trimmed)
        {
            match key.to_ascii_lowercase().as_str() {
                "appid" => app_id = value.trim().parse::<u32>().ok(),
                "name" => name = clean_opt_string(Some(&value)),
                "installdir" => install_dir = clean_opt_string(Some(&value)),
                "sizeondisk" => size_on_disk = value.trim().parse::<u64>().ok(),
                "lastupdated" => last_updated = value.trim().parse::<u64>().ok(),
                "lastplayed" => last_played = value.trim().parse::<u64>().ok(),
                "buildid" => build_id = clean_opt_string(Some(&value)),
                _ => {}
            }
        }
    }

    let app_id = app_id?;
    if app_id == STEAMWORKS_REDIST_APP_ID {
        return None;
    }

    let name = name?;
    let install_dir = install_dir?;

    // Sécurité : `installdir` doit rester strictement relatif sous `steamapps/common` (MOK-29)
    let full_path = safe_join_relative(&steamapps_dir.join("common"), &install_dir)?;
    let install_location = full_path.to_str().and_then(normalize_path);
    let drive = install_location.as_deref().and_then(extract_drive);

    let (size_bytes, size_source) = match size_on_disk {
        Some(bytes) if bytes > 0 => (Some(bytes), SizeSource::SteamManifest),
        _ => (None, SizeSource::Unknown),
    };

    let version = build_id.filter(|b| b != "0").map(|b| format!("build {b}"));

    Some(InstalledItem {
        id: format!("steam:{app_id}"),
        name,
        kind: ItemKind::Game,
        source: ItemSource::Steam,
        publisher: None,
        version,
        install_location,
        drive,
        size_bytes,
        size_source,
        install_date: last_updated.and_then(unix_secs_to_iso_date),
        version_date: None,
        last_used_at: last_played.and_then(unix_secs_to_iso_date),
        uninstall_string: Some(format!("steam://uninstall/{app_id}")),
        display_icon: None,
        icon_cache_path: None,
        steam_app_id: Some(app_id),
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

/// Retourne les chemins racines possibles de Steam sur Windows (Registre + emplacements standards).
#[cfg(windows)]
pub fn detect_steam_root_paths() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    let mut roots = Vec::new();
    let mut seen = HashSet::new();

    let mut push_if_new = |raw: &str| {
        if let Some(path) = trusted_local_path(raw)
            && let Some(norm) = path.to_str().and_then(normalize_path)
        {
            let lower = norm.to_ascii_lowercase();
            let path = PathBuf::from(&norm);
            if path.is_dir() && seen.insert(lower) {
                roots.push(path);
            }
        }
    };

    if let Ok(hkcu_steam) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Software\\Valve\\Steam", KEY_READ)
        && let Ok(path) = hkcu_steam.get_value::<String, _>("SteamPath")
    {
        push_if_new(&path);
    }

    for subkey in [
        "SOFTWARE\\WOW6432Node\\Valve\\Steam",
        "SOFTWARE\\Valve\\Steam",
    ] {
        if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(subkey, KEY_READ)
            && let Ok(path) = key.get_value::<String, _>("InstallPath")
        {
            push_if_new(&path);
        }
    }

    for fallback in ["C:\\Program Files (x86)\\Steam", "C:\\Program Files\\Steam"] {
        push_if_new(fallback);
    }

    roots
}

/// Dossier de données de Steam sur macOS (MOK-50) ; ses autres bibliothèques, y compris sur un
/// volume externe, sont listées dans `libraryfolders.vdf`.
#[cfg(target_os = "macos")]
pub fn detect_steam_root_paths() -> Vec<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join("Library/Application Support/Steam"))
        .filter(|root| root.is_dir())
        .into_iter()
        .collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn detect_steam_root_paths() -> Vec<PathBuf> {
    Vec::new()
}

/// Scanne les bibliothèques Steam à partir d'une liste de dossiers racines fournie
/// (pratique pour la détection système Windows comme pour les tests d'intégration sur fixtures).
pub fn scan_steam_from_roots(steam_roots: &[PathBuf]) -> Vec<InstalledItem> {
    if steam_roots.is_empty() {
        return Vec::new();
    }

    let mut library_roots: Vec<PathBuf> = Vec::new();
    let mut seen_libraries: HashSet<String> = HashSet::new();

    let mut add_library = |path: PathBuf| {
        if let Some(norm) = path.to_str().and_then(normalize_path) {
            let lower = norm.to_ascii_lowercase();
            if seen_libraries.insert(lower) {
                library_roots.push(PathBuf::from(norm));
            }
        }
    };

    for root in steam_roots {
        let vdf_candidates = [
            root.join("steamapps").join("libraryfolders.vdf"),
            root.join("config").join("libraryfolders.vdf"),
        ];

        add_library(root.clone());

        for vdf_path in vdf_candidates {
            if let Some(content) = read_bounded_string(&vdf_path, MAX_MANIFEST_READ_BYTES) {
                for folder in parse_library_folders_vdf(&content) {
                    if let Some(trusted) = trusted_local_path(&folder) {
                        add_library(trusted);
                    }
                }
            }
        }
    }

    let mut games = Vec::new();
    let mut seen_app_ids = HashSet::new();

    for library in library_roots {
        let steamapps = library.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else {
            continue;
        };

        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };

            if !name_str.starts_with("appmanifest_") || !name_str.ends_with(".acf") {
                continue;
            }

            let Some(content) = read_bounded_string(&entry.path(), MAX_MANIFEST_READ_BYTES) else {
                continue;
            };

            if let Some(item) = parse_app_manifest_acf(&content, &steamapps)
                && let Some(app_id) = item.steam_app_id
                && seen_app_ids.insert(app_id)
            {
                games.push(item);
            }
        }
    }

    games
}

/// Scanne les bibliothèques Steam et retourne les jeux installés via les `appmanifest_*.acf`.
pub fn scan_steam_games() -> Vec<InstalledItem> {
    let steam_roots = detect_steam_root_paths();
    scan_steam_from_roots(&steam_roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modern_and_legacy_libraryfolders_vdf() {
        let modern = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
        "label"     ""
    }
    "1"
    {
        "path"      "D:\\Games\\SteamLibrary"
        "totalsize" "1000000000"
    }
}
"#;

        let libs = parse_library_folders_vdf(modern);
        assert_eq!(
            libs,
            vec![
                "C:\\Program Files (x86)\\Steam".to_string(),
                "D:\\Games\\SteamLibrary".to_string()
            ]
        );

        let legacy = r#"
"LibraryFolders"
{
    "TimeNextStatsReport" "1700000000"
    "1" "E:\\SteamGames"
}
"#;
        assert_eq!(
            parse_library_folders_vdf(legacy),
            vec!["E:\\SteamGames".to_string()]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scans_mac_library_and_external_volume() {
        let temp = std::env::temp_dir().join(format!("mokuro_mac_steam_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        let root = temp.join("Library/Application Support/Steam");
        let external = temp.join("Volumes/Jeux/SteamLibrary");
        for (library, id, dir) in [(&root, 620, "Portal 2"), (&external, 730, "Orbit")] {
            let steamapps = library.join("steamapps");
            fs::create_dir_all(steamapps.join("common").join(dir)).unwrap();
            fs::write(
                steamapps.join(format!("appmanifest_{id}.acf")),
                format!(
                    "\"AppState\"\n{{\n\t\"appid\"\t\"{id}\"\n\t\"name\"\t\"{dir}\"\n\t\"installdir\"\t\"{dir}\"\n\t\"SizeOnDisk\"\t\"4096\"\n\t\"LastPlayed\"\t\"1732838400\"\n}}\n"
                ),
            )
            .unwrap();
        }
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\"{}\"\n\t}}\n}}\n",
                root.display(),
                external.display()
            ),
        )
        .unwrap();

        let mut games = scan_steam_from_roots(std::slice::from_ref(&root));
        let _ = fs::remove_dir_all(&temp);
        games.sort_by_key(|g| g.steam_app_id);
        assert_eq!(games.len(), 2);
        assert_eq!(
            games[0].install_location.as_deref(),
            root.join("steamapps/common/Portal 2").to_str()
        );
        assert_eq!(
            games[1].install_location.as_deref(),
            external.join("steamapps/common/Orbit").to_str()
        );
        for game in &games {
            assert_eq!(game.size_bytes, Some(4096));
            assert_eq!(game.size_source, SizeSource::SteamManifest);
            assert_eq!(game.last_used_at.as_deref(), Some("2024-11-29"));
        }
    }

    #[test]
    fn parses_app_manifest_acf_and_filters_redist() {
        let acf = r#"
"AppState"
{
    "appid"         "1091500"
    "Universe"      "1"
    "name"          "Cyberpunk 2077"
    "StateFlags"    "4"
    "installdir"    "Cyberpunk 2077"
    "LastUpdated"   "1732752000"
    "LastPlayed"    "1732838400"
    "SizeOnDisk"    "85899345920"
    "buildid"       "15912345"
    "InstalledDepots"
    {
        "1091501"
        {
            "size"  "12345"
        }
    }
}
"#;

        let steamapps = Path::new("D:\\SteamLibrary\\steamapps");
        let game = parse_app_manifest_acf(acf, steamapps).expect("should parse steam game");

        assert_eq!(game.id, "steam:1091500");
        assert_eq!(game.name, "Cyberpunk 2077");
        assert_eq!(game.kind, ItemKind::Game);
        assert_eq!(game.source, ItemSource::Steam);
        assert_eq!(game.steam_app_id, Some(1091500));
        assert_eq!(
            game.install_location.as_deref(),
            Some("D:\\SteamLibrary\\steamapps\\common\\Cyberpunk 2077")
        );
        assert_eq!(game.drive.as_deref(), Some("D:"));
        assert_eq!(game.size_bytes, Some(85_899_345_920));
        assert_eq!(game.size_source, SizeSource::SteamManifest);
        assert_eq!(game.version.as_deref(), Some("build 15912345"));
        assert_eq!(game.install_date.as_deref(), Some("2024-11-28"));
        assert_eq!(game.last_used_at.as_deref(), Some("2024-11-29"));

        let redist = r#"
"AppState"
{
    "appid"      "228980"
    "name"       "Steamworks Common Redistributables"
    "installdir" "Steamworks Shared"
}
"#;
        assert!(parse_app_manifest_acf(redist, steamapps).is_none());

        // `installdir` absolu refusé (MOK-29)
        let absolute_escape = r#"
"AppState"
{
    "appid"      "123456"
    "name"       "Escape"
    "installdir" "C:\Windows\System32"
}
"#;
        assert!(parse_app_manifest_acf(absolute_escape, steamapps).is_none());
    }
}
