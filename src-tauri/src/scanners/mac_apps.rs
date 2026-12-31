//! Applications macOS des dossiers `Applications` (MOK-47).
//!
//! Parcourt `/Applications`, `/Applications/Utilities` et `~/Applications`, plus un niveau
//! de sous-dossiers (ex. `/Applications/Adobe …/`), sans jamais suivre de lien symbolique.
//! Chaque `.app` est décrit par son `Contents/Info.plist` (XML ou binaire). Les apps système
//! de `/System/Applications` ne sont pas listées.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::fs_guard::{safe_join_relative, should_skip_entry_metadata};
use crate::mac_uninstall::TRASH_UNINSTALL_PREFIX;
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, extract_drive, normalize_path,
};
use crate::scanners::steam::unix_secs_to_iso_date;

/// Plafond de sécurité sur le nombre de bundles examinés.
const MAX_BUNDLES: usize = 5_000;

/// 1er janvier 2001, avant Mac OS X 10.0 : plus tôt, la date est factice (1970, 1980…).
const OLDEST_VERSION_SECS: u64 = 978_307_200;

/// Dossiers parcourus par défaut, dans l'ordre (le premier trouvé l'emporte en cas de doublon).
pub fn default_application_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/Applications/Utilities"),
    ];
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    roots
}

/// Date de la version en place : celle de son `Info.plist`, que chaque mise à jour remplace et
/// qu'un transfert vers un autre Mac conserve.
fn version_date(bundle: &Path) -> Option<String> {
    let modified = fs::metadata(bundle.join("Contents/Info.plist"))
        .and_then(|m| m.modified())
        .ok()?;
    let secs = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
    (secs >= OLDEST_VERSION_SECS)
        .then(|| unix_secs_to_iso_date(secs))
        .flatten()
}

pub fn scan_mac_applications() -> Vec<InstalledItem> {
    scan_application_roots(&default_application_roots())
}

/// Chemins des `.app` de ces racines, sans doublon.
pub(crate) fn application_bundles(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut bundles = Vec::new();
    for root in roots {
        collect_bundles(root, 0, &mut bundles);
    }
    bundles.truncate(MAX_BUNDLES);
    let mut seen_paths = HashSet::new();
    bundles.retain(|bundle| seen_paths.insert(bundle.clone()));
    bundles
}

/// Parcourt des racines données (injectables en test).
pub fn scan_application_roots(roots: &[PathBuf]) -> Vec<InstalledItem> {
    let mut seen_ids = HashSet::new();
    let mut items = Vec::new();
    for bundle in application_bundles(roots) {
        match read_app_bundle(&bundle) {
            Some(item) => {
                if seen_ids.insert(item.id.clone()) {
                    items.push(item);
                }
            }
            None => eprintln!(
                "[mokuro] application ignorée (Info.plist absent ou illisible) : {}",
                bundle.display()
            ),
        }
    }
    items
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !should_skip_entry_metadata(&meta))
}

fn has_app_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("app"))
}

/// Ajoute les `.app` d'un dossier ; descend d'un seul niveau dans les dossiers ordinaires.
fn collect_bundles(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if !is_real_dir(dir) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= MAX_BUNDLES {
            return;
        }
        if !is_real_dir(&path) {
            continue;
        }
        if has_app_extension(&path) {
            out.push(path);
        } else if depth == 0 {
            collect_bundles(&path, depth + 1, out);
        }
    }
}

fn plist_string(dict: &plist::Dictionary, key: &str) -> Option<String> {
    dict.get(key)
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Catégorie de jeu : `public.app-category.games` et ses sous-catégories (`…action-games`).
pub fn is_game_category(category: &str) -> bool {
    let lower = category.to_ascii_lowercase();
    lower
        .strip_prefix("public.app-category.")
        .is_some_and(|rest| rest == "games" || rest.ends_with("-games"))
}

/// Éditeur déduit de l'identifiant de bundle (`com.adobe.Photoshop` → `Adobe`).
pub fn publisher_from_bundle_id(bundle_id: &str) -> Option<String> {
    let mut parts = bundle_id.split('.').filter(|p| !p.is_empty());
    let first = parts.next()?;
    let second = parts.next()?;
    let tld_like = first.len() <= 3 || matches!(first, "info" | "name" | "global");
    let org = if tld_like { second } else { first };
    let mut chars = org.chars();
    let head = chars.next()?;
    Some(head.to_uppercase().chain(chars).collect())
}

/// Une app installée par le Mac App Store contient `Contents/_MASReceipt/receipt` (MOK-48).
pub fn has_app_store_receipt(bundle: &Path) -> bool {
    fs::symlink_metadata(bundle.join("Contents").join("_MASReceipt").join("receipt"))
        .is_ok_and(|meta| meta.is_file())
}

/// `Info.plist` d'un bundle, s'il est lisible et de taille raisonnable.
fn read_info_plist(bundle: &Path) -> Option<plist::Value> {
    let path = bundle.join("Contents").join("Info.plist");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    plist::Value::from_file(&path).ok()
}

/// Identifiant de bundle (`com.editeur.app`) d'un `.app`.
pub fn read_bundle_id(bundle: &Path) -> Option<String> {
    plist_string(
        read_info_plist(bundle)?.as_dictionary()?,
        "CFBundleIdentifier",
    )
}

/// Lit un bundle `.app` ; `None` si son `Info.plist` est absent ou illisible.
pub fn read_app_bundle(bundle: &Path) -> Option<InstalledItem> {
    let value = read_info_plist(bundle)?;
    let dict = value.as_dictionary()?;

    let stem = bundle
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Application");
    let name = plist_string(dict, "CFBundleDisplayName")
        .or_else(|| plist_string(dict, "CFBundleName"))
        .unwrap_or_else(|| stem.to_string());
    let version = plist_string(dict, "CFBundleShortVersionString")
        .or_else(|| plist_string(dict, "CFBundleVersion"));
    let bundle_id = plist_string(dict, "CFBundleIdentifier");
    let kind =
        if plist_string(dict, "LSApplicationCategoryType").is_some_and(|c| is_game_category(&c)) {
            ItemKind::Game
        } else {
            ItemKind::Program
        };
    let display_icon = plist_string(dict, "CFBundleIconFile").and_then(|icon| {
        let file = if Path::new(&icon).extension().is_some() {
            icon
        } else {
            format!("{icon}.icns")
        };
        // Un nom absolu ou contenant `..` désignerait un fichier hors du bundle.
        let path = safe_join_relative(&bundle.join("Contents").join("Resources"), &file)?;
        path.is_file().then(|| path.to_string_lossy().into_owned())
    });

    let location = normalize_path(&bundle.to_string_lossy())?;
    // Pas la date de création du `.app` : elle vient souvent de l'éditeur (MOK-96).
    let install_date = crate::mac_bundle::added_unix_secs(bundle).and_then(unix_secs_to_iso_date);

    Some(InstalledItem {
        id: match &bundle_id {
            Some(id) => format!("mac:{id}"),
            None => format!("mac:path:{location}"),
        },
        name,
        kind,
        source: if has_app_store_receipt(bundle) {
            ItemSource::MacAppStore
        } else {
            ItemSource::MacApp
        },
        publisher: bundle_id
            .as_deref()
            .and_then(publisher_from_bundle_id)
            .or_else(|| crate::mac_signature::developer_name(bundle)),
        version,
        drive: extract_drive(&location),
        uninstall_string: Some(format!("{TRASH_UNINSTALL_PREFIX}{location}")),
        install_location: Some(location),
        size_bytes: None,
        size_source: SizeSource::Unknown,
        install_date,
        version_date: version_date(bundle),
        last_used_at: None,
        display_icon,
        icon_cache_path: None,
        steam_app_id: None,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn temp_dir() -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("mokuro_macapps_{}_{nanos}_{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_app(dir: &Path, name: &str, entries: &[(&str, &str)], binary: bool) -> PathBuf {
        let bundle = dir.join(format!("{name}.app"));
        fs::create_dir_all(bundle.join("Contents/Resources")).unwrap();
        let mut dict = plist::Dictionary::new();
        for (k, v) in entries {
            dict.insert((*k).to_string(), plist::Value::String((*v).to_string()));
        }
        let path = bundle.join("Contents/Info.plist");
        let value = plist::Value::Dictionary(dict);
        if binary {
            value.to_file_binary(&path).unwrap();
        } else {
            value.to_file_xml(&path).unwrap();
        }
        bundle
    }

    #[test]
    fn install_date_is_the_arrival_on_this_mac_not_the_publisher_creation_date() {
        use std::os::darwin::fs::FileTimesExt;
        use std::time::Duration;

        let root = temp_dir();
        let bundle = make_app(
            &root,
            "Old",
            &[("CFBundleIdentifier", "com.acme.old")],
            false,
        );
        let set_times = |path: &Path, secs: u64| {
            let time = UNIX_EPOCH + Duration::from_secs(secs);
            let times = fs::FileTimes::new().set_modified(time).set_created(time);
            fs::File::open(path).unwrap().set_times(times).unwrap();
        };
        let plist = bundle.join("Contents/Info.plist");
        set_times(&plist, 1_679_961_600); // 28/03/2023
        set_times(&bundle, 1_679_961_600);
        let now = || {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            unix_secs_to_iso_date(now.as_secs())
        };

        let before = now();
        let item = &scan_application_roots(std::slice::from_ref(&root))[0];
        assert!(item.install_date == before || item.install_date == now());
        assert_eq!(item.version_date.as_deref(), Some("2023-03-28"));

        // Date factice : inconnue plutôt que fausse.
        set_times(&plist, 315_532_800); // 01/01/1980
        assert_eq!(version_date(&bundle), None);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reads_xml_and_binary_plists_detects_games_and_skips_broken_bundles() {
        let root = temp_dir();
        make_app(
            &root,
            "Editor",
            &[
                ("CFBundleName", "Editor"),
                ("CFBundleDisplayName", "Super Editor"),
                ("CFBundleShortVersionString", "2.4.1"),
                ("CFBundleIdentifier", "com.acme.editor"),
                ("CFBundleIconFile", "AppIcon"),
            ],
            false,
        );
        fs::write(
            root.join("Editor.app/Contents/Resources/AppIcon.icns"),
            b"icns",
        )
        .unwrap();
        make_app(
            &root.join("Nebula Studio"),
            "Nebula Drift",
            &[
                ("CFBundleName", "Nebula Drift"),
                ("CFBundleVersion", "77"),
                ("CFBundleIdentifier", "io.nebula.drift"),
                (
                    "LSApplicationCategoryType",
                    "public.app-category.action-games",
                ),
            ],
            true,
        );
        // Bundle sans Info.plist : ignoré sans plantage.
        fs::create_dir_all(root.join("Broken.app/Contents")).unwrap();
        // Deux niveaux de profondeur : non parcouru.
        make_app(
            &root.join("a/b"),
            "Deep",
            &[("CFBundleIdentifier", "com.deep.app")],
            false,
        );
        // Lien symbolique vers une app : jamais suivi.
        std::os::unix::fs::symlink(root.join("Editor.app"), root.join("Alias.app")).unwrap();

        let items = scan_application_roots(&[root.clone(), root.join("missing")]);
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Super Editor", "Nebula Drift"]);

        let editor = &items[0];
        assert_eq!(editor.id, "mac:com.acme.editor");
        assert_eq!(editor.source, ItemSource::MacApp);
        assert_eq!(editor.kind, ItemKind::Program);
        assert_eq!(editor.version.as_deref(), Some("2.4.1"));
        assert_eq!(editor.publisher.as_deref(), Some("Acme"));
        assert_eq!(editor.drive.as_deref(), Some("/"));
        assert!(editor.install_date.is_some());
        assert!(
            editor
                .display_icon
                .as_deref()
                .is_some_and(|p| p.ends_with("AppIcon.icns"))
        );

        let game = &items[1];
        assert_eq!(game.kind, ItemKind::Game);
        assert_eq!(game.version.as_deref(), Some("77"));
        assert_eq!(game.publisher.as_deref(), Some("Nebula"));
        assert!(
            game.install_location
                .as_deref()
                .is_some_and(|p| p.ends_with("Nebula Studio/Nebula Drift.app"))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn icon_name_cannot_point_outside_the_bundle() {
        let root = temp_dir();
        let outside = root.join("secret.icns");
        fs::write(&outside, b"icns").unwrap();
        for (i, icon) in ["../../../secret.icns", outside.to_str().unwrap()]
            .into_iter()
            .enumerate()
        {
            let bundle = make_app(
                &root,
                &format!("App{i}"),
                &[("CFBundleName", "App"), ("CFBundleIconFile", icon)],
                false,
            );
            assert_eq!(
                read_app_bundle(&bundle).unwrap().display_icon,
                None,
                "{icon}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_bundle_ids_keep_the_first_root() {
        let first = temp_dir();
        let second = temp_dir();
        make_app(
            &first,
            "Tool",
            &[
                ("CFBundleIdentifier", "org.tool.app"),
                ("CFBundleName", "Tool A"),
            ],
            false,
        );
        make_app(
            &second,
            "Tool",
            &[
                ("CFBundleIdentifier", "org.tool.app"),
                ("CFBundleName", "Tool B"),
            ],
            false,
        );
        make_app(&second, "NoId", &[("CFBundleName", "No Id")], false);
        let items = scan_application_roots(&[first.clone(), second.clone()]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Tool A");
        assert!(items[1].id.starts_with("mac:path:/"));
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }

    #[test]
    fn categories_and_publishers() {
        assert!(is_game_category("public.app-category.games"));
        assert!(is_game_category("public.app-category.puzzle-games"));
        assert!(!is_game_category("public.app-category.developer-tools"));
        assert_eq!(
            publisher_from_bundle_id("com.adobe.Photoshop").as_deref(),
            Some("Adobe")
        );
        assert_eq!(
            publisher_from_bundle_id("org.mozilla.firefox").as_deref(),
            Some("Mozilla")
        );
        assert_eq!(
            publisher_from_bundle_id("valvesoftware.steam").as_deref(),
            Some("Valvesoftware")
        );
        assert_eq!(publisher_from_bundle_id("single"), None);
    }

    #[test]
    fn marks_mac_app_store_apps_without_duplicating_them() {
        let root = temp_dir();
        let store = make_app(
            &root,
            "Store App",
            &[("CFBundleIdentifier", "com.store.app")],
            false,
        );
        fs::create_dir_all(store.join("Contents/_MASReceipt")).unwrap();
        fs::write(store.join("Contents/_MASReceipt/receipt"), b"receipt").unwrap();
        // Dossier _MASReceipt vide : app téléchargée, pas du Mac App Store.
        let web = make_app(
            &root,
            "Web App",
            &[("CFBundleIdentifier", "com.web.app")],
            true,
        );
        fs::create_dir_all(web.join("Contents/_MASReceipt")).unwrap();

        let items = scan_application_roots(&[root.clone(), root.clone()]);
        assert_eq!(items.len(), 2);
        let source_of = |id: &str| items.iter().find(|i| i.id == id).map(|i| i.source);
        assert_eq!(
            source_of("mac:com.store.app"),
            Some(ItemSource::MacAppStore)
        );
        assert_eq!(source_of("mac:com.web.app"), Some(ItemSource::MacApp));
        let _ = fs::remove_dir_all(&root);
    }
}
