//! Restes d'applications dans `~/Library` (macOS, MOK-52).
//!
//! Un élément est rattaché à une application par son identifiant de bundle
//! (`com.editeur.app`), sinon par son nom. Dans le doute, il n'est pas listé : tout ce qui
//! appartient à Apple, à une application encore présente sur le Mac ou au même éditeur qu'une
//! application installée est écarté.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::NSString;

use crate::footprint::{
    CompanionDir, FootprintCategory, InstalledIndex, OrphanConfidence, OrphanDirStats,
    OrphanLeftover, extract_item_match_keys, inspect_orphan_dir, is_protected_folder_name,
    normalize_match_key,
};
use crate::fs_guard::{
    allocated_file_size_bytes, is_safe_scannable_dir, should_skip_entry_metadata,
};
use crate::icons::icon_cache_stem;
use crate::mac_uninstall::is_in_trash;
use crate::models::InstalledItem;
use crate::scanners::mac_apps::read_bundle_id;
use crate::scanners::steam::unix_secs_to_iso_date;

/// Sous-dossiers de `~/Library` explorés.
const ZONES: [(FootprintCategory, &str); 9] = [
    (
        FootprintCategory::MacApplicationSupport,
        "Application Support",
    ),
    (FootprintCategory::MacCaches, "Caches"),
    (FootprintCategory::MacPreferences, "Preferences"),
    (FootprintCategory::MacContainers, "Containers"),
    (FootprintCategory::MacGroupContainers, "Group Containers"),
    (FootprintCategory::MacSavedState, "Saved Application State"),
    (FootprintCategory::MacLogs, "Logs"),
    (FootprintCategory::MacHttpStorages, "HTTPStorages"),
    (FootprintCategory::MacWebkit, "WebKit"),
];

/// Dossiers de macOS ou d'outils partagés, nommés sans identifiant `com.apple.`.
/// `MobileSync` contient les sauvegardes d'iPhone.
const PROTECTED_NAMES: &[&str] = &[
    "addressbook",
    "amsdatamigratortool",
    "animoji",
    "app store",
    "appstore",
    "arfilecache",
    "askpermissiond",
    "assistant",
    "baseband",
    "callhistorydb",
    "callhistorytransactions",
    "categories",
    "clouddocs",
    "cloudkit",
    "contactsd",
    "controlcenter",
    "coresimulator",
    "crashpad-handler",
    "crashreporter",
    "diagnosticreports",
    "differentialprivacy",
    "discrecording",
    "diskimages",
    "dock",
    "facetime",
    "familycircle",
    "familycircled",
    "fileprovider",
    "gamekit",
    "geoservices",
    "homebrew",
    "homeenergyd",
    "icdd",
    "icloudmailagent",
    "identityservicesd",
    "intelligenceflow",
    "jna",
    "knowledge",
    "locationaccessstored",
    "lsmimagecache",
    "mbuseragent",
    "mobilesync",
    "ms-playwright",
    "networkserviceproxy",
    "node-gyp",
    "passkit",
    "privacypreservingmeasurement",
    "sesstorage",
    "sharedimagecache",
    "siritts",
    "sirittsservice",
    "spotlight",
    "syncservices",
    "temporaryitems",
    "tipsd",
    "trickplay",
    "tvapp_bag",
    "xcode",
];

/// Hébergeurs dont le préfixe est partagé par des éditeurs sans lien entre eux.
const SHARED_PREFIXES: &[&str] = &[
    "com.github",
    "io.github",
    "com.gitlab",
    "io.gitlab",
    "com.electron",
];

const RECENT_DAYS: u64 = 30;
const SECONDS_PER_DAY: u64 = 86_400;

/// Ce que macOS sait d'un identifiant de bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPresence {
    Present,
    /// L'application est dans la Corbeille : ses restes sont bien les siens.
    InTrash,
    Unknown,
}

/// Interroge LaunchServices, qui connaît aussi les applications hors de `/Applications`.
pub fn system_app_presence(bundle_id: &str) -> AppPresence {
    autoreleasepool(|_| {
        let url = NSWorkspace::sharedWorkspace()
            .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id));
        match url
            .and_then(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
        {
            Some(path) if is_in_trash(&path) => AppPresence::InTrash,
            Some(_) => AppPresence::Present,
            None => AppPresence::Unknown,
        }
    })
}

/// Identifiant de bundle plausible : au moins trois parties (`com.editeur.app`).
fn is_bundle_id(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() >= 3
        && parts[0].len() >= 2
        && parts[0].bytes().all(|b| b.is_ascii_lowercase())
        && parts.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

/// Identifiant porté par le nom d'une entrée, une fois retirés le suffixe de la zone et le
/// préfixe d'équipe ou de groupe (`ABCDE12345.`, `group.`).
fn bundle_id_from_name(category: FootprintCategory, name: &str) -> Option<String> {
    let base = match category {
        FootprintCategory::MacPreferences => name.strip_suffix(".plist")?,
        FootprintCategory::MacSavedState => name.strip_suffix(".savedState")?,
        FootprintCategory::MacHttpStorages => name.strip_suffix(".binarycookies").unwrap_or(name),
        FootprintCategory::MacGroupContainers => {
            let without_team = match name.split_once('.') {
                Some((team, rest))
                    if team.len() == 10
                        && team
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) =>
                {
                    rest
                }
                _ => name,
            };
            without_team.strip_prefix("group.").unwrap_or(without_team)
        }
        _ => name,
    };
    is_bundle_id(base).then(|| base.to_string())
}

fn is_protected_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    lower.contains("com.apple")
        || lower.contains("is.workflow")
        || lower.contains("com.mokuro.")
        || PROTECTED_NAMES.contains(&lower.as_str())
        || PROTECTED_NAMES.contains(&stem)
}

fn is_same_or_child(id: &str, parent: &str) -> bool {
    id.strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Les deux premières parties de l'identifiant (`com.editeur`), sauf hébergeur partagé.
fn vendor_prefix(id: &str) -> Option<&str> {
    let end = id.match_indices('.').nth(1).map_or(id.len(), |(i, _)| i);
    let vendor = &id[..end];
    (vendor.contains('.') && !SHARED_PREFIXES.contains(&vendor)).then_some(vendor)
}

/// Identifiants des applications de l'inventaire, en minuscules.
fn installed_bundle_ids(items: &[InstalledItem]) -> HashSet<String> {
    items.iter().filter_map(item_bundle_id).collect()
}

fn item_bundle_id(item: &InstalledItem) -> Option<String> {
    item.id
        .strip_prefix("mac:")
        .filter(|id| !id.starts_with("path:"))
        .map(ToString::to_string)
        .or_else(|| {
            let location = Path::new(item.install_location.as_deref()?);
            location
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
                .then(|| read_bundle_id(location))
                .flatten()
        })
        .map(|id| id.to_ascii_lowercase())
}

fn belongs_to_installed(id: &str, installed: &HashSet<String>) -> bool {
    let id = id.to_ascii_lowercase();
    installed.iter().any(|known| {
        is_same_or_child(&id, known)
            || is_same_or_child(known, &id)
            || vendor_prefix(&id).is_some_and(|vendor| vendor_prefix(known) == Some(vendor))
    })
}

/// Cherche l'application, ou celle dont l'identifiant est un composant
/// (`com.editeur.app.widget` → `com.editeur.app`).
fn presence_of(id: &str, lookup: &dyn Fn(&str) -> AppPresence) -> AppPresence {
    let mut current = id;
    loop {
        let found = lookup(current);
        if found != AppPresence::Unknown {
            return found;
        }
        match current.rsplit_once('.') {
            Some((parent, _)) if parent.contains('.') => current = parent,
            _ => return AppPresence::Unknown,
        }
    }
}

fn mtime_secs(meta: &fs::Metadata) -> Option<u64> {
    let since_epoch = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(since_epoch.as_secs())
}

/// Caches, journaux et états de fenêtres : leurs bases de données n'ont rien de personnel.
fn is_disposable(category: FootprintCategory) -> bool {
    matches!(
        category,
        FootprintCategory::MacCaches
            | FootprintCategory::MacLogs
            | FootprintCategory::MacSavedState
            | FootprintCategory::MacHttpStorages
    )
}

fn has_user_documents(container: &Path) -> bool {
    fs::read_dir(container.join("Data/Documents"))
        .is_ok_and(|entries| entries.flatten().any(|e| e.file_name() != ".DS_Store"))
}

/// Confiance : identifiant exact → élevée ; nom seul ou dossier partagé → moyenne au mieux.
fn classify(
    category: FootprintCategory,
    by_bundle_id: bool,
    presence: AppPresence,
    inactive_days: Option<u64>,
    sensitive: bool,
    documents: bool,
) -> (OrphanConfidence, String) {
    if sensitive {
        return (
            OrphanConfidence::Low,
            "Contient une base de données, une clé ou un coffre : vérifiez avant de nettoyer."
                .into(),
        );
    }
    if documents {
        return (
            OrphanConfidence::Medium,
            "Contient peut-être des documents créés avec l'application : vérifiez avant de nettoyer.".into(),
        );
    }
    if by_bundle_id && presence == AppPresence::InTrash {
        return (
            OrphanConfidence::High,
            "L'application correspondante est dans la Corbeille.".into(),
        );
    }
    let recent = inactive_days.is_none_or(|days| days < RECENT_DAYS);
    let age = inactive_days.map_or_else(
        || "date de modification inconnue".to_string(),
        |days| format!("dernière modification il y a {days} jour(s)"),
    );
    match (by_bundle_id, recent) {
        (true, false) if category != FootprintCategory::MacGroupContainers => (
            OrphanConfidence::High,
            format!("Aucune application de ce Mac ne porte cet identifiant ; {age}."),
        ),
        (true, _) => (
            OrphanConfidence::Medium,
            format!("Aucune application de ce Mac ne porte cet identifiant ; {age}."),
        ),
        (false, false) => (
            OrphanConfidence::Medium,
            format!("Rapproché par le nom seulement : aucune application correspondante ; {age}."),
        ),
        (false, true) => (
            OrphanConfidence::Low,
            format!("Rapproché par le nom seulement, et utilisé récemment ; {age}."),
        ),
    }
}

/// Résultat brut du parcours ; `unreadable` liste ce que macOS a refusé de laisser lire.
#[derive(Debug, Default)]
pub struct MacLeftovers {
    pub items: Vec<OrphanLeftover>,
    pub unreadable: Vec<String>,
    pub cancelled: bool,
}

/// Cherche les restes d'applications absentes du Mac. Sous `min_size_bytes`, un élément n'est
/// gardé que s'il accompagne un reste plus gros, ou si son application est dans la Corbeille.
/// Sans `can_read_containers`, les conteneurs sont signalés sans être ouverts : les lire ferait
/// apparaître une demande de macOS (MOK-55).
pub fn scan(
    library: &Path,
    installed: &[InstalledItem],
    min_size_bytes: u64,
    now_secs: u64,
    cancel: &AtomicBool,
    lookup: &dyn Fn(&str) -> AppPresence,
    can_read_containers: bool,
) -> MacLeftovers {
    let ids = installed_bundle_ids(installed);
    let names = InstalledIndex::from_items(installed);
    let mut presences: HashMap<String, AppPresence> = HashMap::new();
    let mut found: Vec<(OrphanLeftover, Option<String>, AppPresence)> = Vec::new();
    let mut out = MacLeftovers::default();

    for (category, folder) in ZONES {
        let zone = library.join(folder);
        let entries = match fs::read_dir(&zone) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                out.unreadable.push(zone.to_string_lossy().into_owned());
                continue;
            }
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                out.cancelled = true;
                return out;
            }
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if is_protected_name(&name) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if should_skip_entry_metadata(&meta) {
                continue;
            }

            let bundle_id = bundle_id_from_name(category, &name);
            let presence = match &bundle_id {
                Some(id) => {
                    if belongs_to_installed(id, &ids) {
                        continue;
                    }
                    let presence = *presences
                        .entry(id.clone())
                        .or_insert_with(|| presence_of(id, lookup));
                    if presence == AppPresence::Present {
                        continue;
                    }
                    presence
                }
                None => {
                    let named_zone = matches!(
                        category,
                        FootprintCategory::MacApplicationSupport
                            | FootprintCategory::MacCaches
                            | FootprintCategory::MacLogs
                    );
                    if !named_zone
                        || !meta.is_dir()
                        || is_protected_folder_name(&name)
                        || names.matches_name(&name)
                    {
                        continue;
                    }
                    AppPresence::Unknown
                }
            };

            if is_container(category) && !can_read_containers {
                out.unreadable.push(path.to_string_lossy().into_owned());
                continue;
            }

            let stats = if meta.is_dir() {
                match inspect_orphan_dir(&path, cancel) {
                    Some(stats) => stats,
                    None => continue,
                }
            } else {
                OrphanDirStats {
                    size_bytes: allocated_file_size_bytes(&path, &meta),
                    newest_mtime_secs: mtime_secs(&meta),
                    ..Default::default()
                }
            };
            let path_text = path.to_string_lossy().into_owned();
            // Une taille partielle serait trompeuse : on signale, sans proposer de nettoyer.
            if stats.unreadable {
                out.unreadable.push(path_text);
                continue;
            }
            if stats.size_bytes == 0 {
                continue;
            }

            let sensitive = stats.contains_sensitive_files && !is_disposable(category);
            let documents =
                category == FootprintCategory::MacContainers && has_user_documents(&path);
            let inactive_days = stats
                .newest_mtime_secs
                .map(|secs| now_secs.saturating_sub(secs) / SECONDS_PER_DAY);
            let (confidence, reason) = classify(
                category,
                bundle_id.is_some(),
                presence,
                inactive_days,
                sensitive,
                documents,
            );
            found.push((
                OrphanLeftover {
                    id: format!("orphan:{}", icon_cache_stem(&path_text)),
                    name,
                    category,
                    path: path_text,
                    size_bytes: stats.size_bytes,
                    last_modified_date: stats.newest_mtime_secs.and_then(unix_secs_to_iso_date),
                    inactive_days,
                    confidence,
                    reason,
                    probable_saves: false,
                    contains_sensitive_files: sensitive,
                },
                bundle_id,
                presence,
            ));
        }
    }

    let large_ids: HashSet<String> = found
        .iter()
        .filter(|(item, _, _)| item.size_bytes >= min_size_bytes)
        .filter_map(|(_, id, _)| id.clone())
        .collect();
    out.items = found
        .into_iter()
        .filter(|(item, id, presence)| {
            item.size_bytes >= min_size_bytes
                || *presence == AppPresence::InTrash
                || id.as_ref().is_some_and(|id| large_ids.contains(id))
        })
        .map(|(item, _, _)| item)
        .collect();
    out
}

/// Conteneurs des applications : leur contenu est protégé par macOS.
fn is_container(category: FootprintCategory) -> bool {
    matches!(
        category,
        FootprintCategory::MacContainers | FootprintCategory::MacGroupContainers
    )
}

/// Données d'une application ; `partial` si une partie n'a pas pu être lue.
#[derive(Debug, Default)]
pub struct MacCompanions {
    pub dirs: Vec<CompanionDir>,
    pub partial: bool,
}

/// Données d'une application installée. Sans `can_read_containers`, ses conteneurs ne sont pas
/// ouverts : ouvrir une simple fiche ferait apparaître une demande d'autorisation de macOS.
pub fn companion_dirs(
    library: &Path,
    item: &InstalledItem,
    cancel: &AtomicBool,
    can_read_containers: bool,
) -> MacCompanions {
    let id = item_bundle_id(item);
    let keys = extract_item_match_keys(item);
    let mut out = MacCompanions::default();
    for (category, folder) in ZONES {
        let entries = match fs::read_dir(library.join(folder)) {
            Ok(entries) => entries,
            Err(e) => {
                out.partial |= e.kind() == ErrorKind::PermissionDenied;
                continue;
            }
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let matches = match bundle_id_from_name(category, &name) {
                Some(entry_id) => id
                    .as_deref()
                    .is_some_and(|id| is_same_or_child(&entry_id.to_ascii_lowercase(), id)),
                None => {
                    matches!(
                        category,
                        FootprintCategory::MacApplicationSupport
                            | FootprintCategory::MacCaches
                            | FootprintCategory::MacLogs
                    ) && keys.contains(&normalize_match_key(&name))
                }
            };
            if !matches {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if should_skip_entry_metadata(&meta) {
                continue;
            }
            if is_container(category) && !can_read_containers {
                out.partial = true;
                continue;
            }
            let size_bytes = if meta.is_dir() {
                inspect_orphan_dir(&path, cancel).map_or(0, |stats| {
                    out.partial |= stats.unreadable;
                    stats.size_bytes
                })
            } else {
                allocated_file_size_bytes(&path, &meta)
            };
            if size_bytes > 0 {
                out.dirs.push(CompanionDir {
                    category,
                    label: format!("~/Library/{folder}"),
                    path: path.to_string_lossy().into_owned(),
                    size_bytes,
                });
            }
        }
    }
    out
}

/// Revalide un reste juste avant de l'ouvrir, de l'archiver ou de le mettre à la Corbeille :
/// entrée directe d'une zone connue, jamais protégée, et application toujours absente.
pub fn validate_target(
    target: &str,
    library: &Path,
    lookup: &dyn Fn(&str) -> AppPresence,
) -> Result<PathBuf, String> {
    let path = Path::new(target);
    let refused = || {
        "Opération bloquée : cet élément n'est pas un reste d'application de ~/Library.".to_string()
    };
    if !is_safe_scannable_dir(target) {
        return Err(refused());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(refused)?;
    let meta = fs::symlink_metadata(path)
        .map_err(|_| "Cet élément n'existe plus sur le disque.".to_string())?;
    if should_skip_entry_metadata(&meta) || is_protected_name(name) {
        return Err(refused());
    }
    let canonical = fs::canonicalize(path).map_err(|_| refused())?;
    let parent = canonical.parent().ok_or_else(refused)?;
    let (category, _) = ZONES
        .into_iter()
        .find(|(_, folder)| fs::canonicalize(library.join(folder)).is_ok_and(|zone| zone == parent))
        .ok_or_else(refused)?;
    match bundle_id_from_name(category, name) {
        Some(id) if presence_of(&id, lookup) == AppPresence::Present => Err(
            "Opération bloquée : l'application correspondante est de nouveau installée."
                .to_string(),
        ),
        None if is_protected_folder_name(name) || !meta.is_dir() => Err(refused()),
        _ => Ok(canonical),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};
    use std::os::unix::fs::PermissionsExt;

    const KB: usize = 1024;

    fn library(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("mokuro_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (_, folder) in ZONES {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        root
    }

    fn put(library: &Path, dir: &str, file: &str, bytes: usize) {
        fs::create_dir_all(library.join(dir)).unwrap();
        fs::write(library.join(dir).join(file), vec![1u8; bytes]).unwrap();
    }

    fn app(id: &str, name: &str) -> InstalledItem {
        InstalledItem {
            id: format!("mac:{id}"),
            name: name.to_string(),
            kind: ItemKind::Program,
            source: ItemSource::MacApp,
            publisher: None,
            version: None,
            install_location: Some(format!("/Applications/{name}.app")),
            drive: None,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        }
    }

    fn absent(_: &str) -> AppPresence {
        AppPresence::Unknown
    }

    /// Dans 100 jours : les fichiers créés par le test sont alors anciens.
    fn later() -> u64 {
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap();
        now.as_secs() + 100 * SECONDS_PER_DAY
    }

    fn names(result: &MacLeftovers) -> HashSet<&str> {
        result.items.iter().map(|item| item.name.as_str()).collect()
    }

    #[test]
    fn lists_only_leftovers_of_missing_apps() {
        let lib = library("restes");
        put(&lib, "Caches/org.gone.player", "Cache.db", 64 * KB);
        put(&lib, "Containers/org.gone.player", "data", 32 * KB);
        put(&lib, "Preferences", "org.gone.player.plist", 512);
        put(&lib, "Application Support/VieuxLogiciel", "data", 64 * KB);
        // Petit fichier isolé, sans autre reste de la même application.
        put(&lib, "Preferences", "org.tiny.tool.plist", 512);
        // Apple, application installée, son composant, son éditeur, son groupe et son nom.
        put(&lib, "Containers/com.apple.Notes", "data", 64 * KB);
        put(
            &lib,
            "Group Containers/group.com.apple.notes",
            "data",
            64 * KB,
        );
        put(&lib, "Application Support/MobileSync", "backup", 64 * KB);
        put(&lib, "Caches/io.nebula.editor", "data", 64 * KB);
        put(&lib, "Containers/io.nebula.editor.widget", "data", 64 * KB);
        put(&lib, "Caches/io.nebula.shared", "data", 64 * KB);
        put(
            &lib,
            "Group Containers/ABCDE12345.io.nebula.editor",
            "data",
            64 * KB,
        );
        put(&lib, "Application Support/Nebula Editor", "data", 64 * KB);
        // Application hors inventaire, connue de macOS.
        put(&lib, "Caches/net.elsewhere.app.helper", "data", 64 * KB);
        let lookup = |id: &str| {
            if id == "net.elsewhere.app" {
                AppPresence::Present
            } else {
                AppPresence::Unknown
            }
        };

        let installed = [app("io.nebula.editor", "Nebula Editor")];
        let cancel = AtomicBool::new(false);
        let result = scan(
            &lib,
            &installed,
            16 * KB as u64,
            later(),
            &cancel,
            &lookup,
            true,
        );
        assert_eq!(
            names(&result),
            HashSet::from(["org.gone.player", "org.gone.player.plist", "VieuxLogiciel"])
        );
        assert_eq!(result.items.len(), 4);
        assert!(result.unreadable.is_empty());
        for item in &result.items {
            let expected = if item.name == "VieuxLogiciel" {
                OrphanConfidence::Medium
            } else {
                OrphanConfidence::High
            };
            assert_eq!(item.confidence, expected, "{}", item.path);
            assert!(validate_target(&item.path, &lib, &absent).is_ok());
        }

        // Caches, Application Support, conteneur du composant et conteneur de groupe.
        let all = companion_dirs(&lib, &installed[0], &cancel, true);
        assert_eq!(all.dirs.len(), 4, "{all:?}");
        assert!(!all.partial);
        let limited = companion_dirs(&lib, &installed[0], &cancel, false);
        assert_eq!(limited.dirs.len(), 2, "{limited:?}");
        assert!(limited.partial);

        // Sans l'accès complet : le conteneur est signalé, pas ouvert ni listé.
        let limited = scan(&lib, &installed, 0, later(), &cancel, &lookup, false);
        assert!(!limited.items.iter().any(|i| i.path.contains("Containers")));
        assert_eq!(limited.unreadable.len(), 1, "{:?}", limited.unreadable);
        assert!(limited.unreadable[0].ends_with("Containers/org.gone.player"));
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn unreadable_folder_is_reported_not_counted_as_empty() {
        let lib = library("illisible");
        put(&lib, "Containers/org.gone.vault/Data", "data", 64 * KB);
        let locked = lib.join("Containers/org.gone.vault/Data");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = scan(
            &lib,
            &[],
            0,
            later(),
            &AtomicBool::new(false),
            &absent,
            true,
        );
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(result.items.is_empty());
        assert_eq!(result.unreadable.len(), 1);
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn confidence_follows_identity_age_and_content() {
        use FootprintCategory::{MacApplicationSupport as Support, MacGroupContainers as Group};
        let level = |category, by_id, presence, days, sensitive, documents| {
            classify(category, by_id, presence, days, sensitive, documents).0
        };
        let unknown = AppPresence::Unknown;
        assert_eq!(
            level(Support, true, unknown, Some(90), false, false),
            OrphanConfidence::High
        );
        assert_eq!(
            level(Support, true, unknown, Some(2), false, false),
            OrphanConfidence::Medium
        );
        assert_eq!(
            level(Support, true, AppPresence::InTrash, Some(0), false, false),
            OrphanConfidence::High
        );
        assert_eq!(
            level(Group, true, unknown, Some(900), false, false),
            OrphanConfidence::Medium
        );
        assert_eq!(
            level(Support, false, unknown, Some(900), false, false),
            OrphanConfidence::Medium
        );
        assert_eq!(
            level(Support, true, unknown, Some(900), false, true),
            OrphanConfidence::Medium
        );
        assert_eq!(
            level(Support, true, unknown, Some(900), true, false),
            OrphanConfidence::Low
        );
    }

    #[test]
    fn target_must_be_a_direct_unprotected_entry_of_a_known_zone() {
        let lib = library("cible");
        put(&lib, "Caches/org.gone.player/sub", "data", KB);
        put(&lib, "Caches/com.apple.Safari", "data", KB);
        put(&lib, "Keychains/org.gone.player", "data", KB);
        std::os::unix::fs::symlink(lib.join("Keychains"), lib.join("Caches/org.gone.link"))
            .unwrap();
        let target = |rel: &str| lib.join(rel).to_string_lossy().into_owned();

        assert!(validate_target(&target("Caches/org.gone.player"), &lib, &absent).is_ok());
        for rel in [
            "Caches",
            "Caches/org.gone.player/sub",
            "Caches/com.apple.Safari",
            "Caches/org.gone.link",
            "Caches/../Keychains/org.gone.player",
            "Keychains/org.gone.player",
        ] {
            assert!(
                validate_target(&target(rel), &lib, &absent).is_err(),
                "{rel}"
            );
        }
        let back = |_: &str| AppPresence::Present;
        assert!(validate_target(&target("Caches/org.gone.player"), &lib, &back).is_err());
        let _ = fs::remove_dir_all(&lib);
    }

    #[test]
    fn reads_bundle_ids_from_each_zone_naming() {
        use FootprintCategory as C;
        for (category, name, expected) in [
            (
                C::MacPreferences,
                "org.gone.app.plist",
                Some("org.gone.app"),
            ),
            (C::MacPreferences, "loginwindow.plist", None),
            (
                C::MacSavedState,
                "org.gone.app.savedState",
                Some("org.gone.app"),
            ),
            (
                C::MacHttpStorages,
                "org.gone.app.binarycookies",
                Some("org.gone.app"),
            ),
            (
                C::MacGroupContainers,
                "ABCDE12345.group.org.gone.app",
                Some("org.gone.app"),
            ),
            (
                C::MacGroupContainers,
                "group.org.gone.app",
                Some("org.gone.app"),
            ),
            (C::MacCaches, "Mon App 1.2.3", None),
        ] {
            assert_eq!(
                bundle_id_from_name(category, name).as_deref(),
                expected,
                "{name}"
            );
        }
    }
}
