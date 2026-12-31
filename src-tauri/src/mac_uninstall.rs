//! Désinstallation sous macOS (MOK-52) : mise à la Corbeille d'un `.app`, ou Homebrew.
//!
//! - Le plan est reconstruit côté Rust depuis l'inventaire ; aucun chemin ne vient du frontend.
//! - Une application ouverte, protégée par macOS ou hors des dossiers `Applications` est refusée.
//! - Mokuro ne supprime rien lui-même : il demande à macOS un déplacement vers la Corbeille,
//!   puis vérifie que l'élément s'y trouve.

use std::fs;
use std::io::ErrorKind;
use std::os::macos::fs::MetadataExt;
use std::path::{Path, PathBuf};

use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{NSFileManager, NSString, NSURL};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::actions::{UninstallMethod, UninstallPlan};
use crate::homebrew::{find_brew_prefix, is_valid_brew_name, uninstall_cask};
use crate::mac_bundle::is_app_bundle;
use crate::mac_leftovers::{AppPresence, system_app_presence};
use crate::models::{InstalledItem, ItemSource};
use crate::scanners::mac_apps::default_application_roots;

/// Préfixes de `uninstall_string` posés par les scanners macOS.
pub const TRASH_UNINSTALL_PREFIX: &str = "trash:";
pub const BREW_CASK_UNINSTALL_PREFIX: &str = "brew uninstall --cask ";

/// Protection de l'intégrité du système (`SF_RESTRICTED`, `<sys/stat.h>`).
const SF_RESTRICTED: u32 = 0x0008_0000;
/// Code Cocoa « autorisation d'écriture refusée » (`NSFileWriteNoPermissionError`).
const NO_PERMISSION_CODE: isize = 513;

/// Construit le plan d'une application macOS, après toutes les vérifications.
pub fn build_plan(item: &InstalledItem) -> Result<UninstallPlan, String> {
    let raw = item
        .uninstall_string
        .as_deref()
        .ok_or_else(|| "Cette application ne peut pas être désinstallée ici.".to_string())?;
    let location = item.install_location.as_deref().map(Path::new);

    if item.source == ItemSource::HomebrewCask {
        let token = raw
            .strip_prefix(BREW_CASK_UNINSTALL_PREFIX)
            .filter(|token| is_valid_brew_name(token))
            .ok_or_else(|| "Nom de paquet Homebrew invalide.".to_string())?;
        let prefix = find_brew_prefix().ok_or_else(|| "Homebrew est introuvable.".to_string())?;
        if let Some(app) = location.filter(|path| is_app_bundle(path)) {
            ensure_not_running(app)?;
        }
        return Ok(UninstallPlan::new_mac(
            item,
            UninstallMethod::Brew,
            prefix.join("bin/brew").to_string_lossy().into_owned(),
            ["uninstall", "--cask", "--", token].map(String::from).to_vec(),
            vec![
                "Homebrew supprime l'application sans passer par la Corbeille : elle devra être réinstallée pour revenir en arrière."
                    .to_string(),
            ],
        ));
    }

    let app = raw
        .strip_prefix(TRASH_UNINSTALL_PREFIX)
        .map(Path::new)
        .filter(|path| Some(*path) == location)
        .ok_or_else(|| "Incohérence entre l'application et son emplacement.".to_string())?;
    let app = check_removable_app(app, &default_application_roots())?;
    let mut warnings = Vec::new();
    if let Some(name) = vendor_uninstaller(&app) {
        warnings.push(format!(
            "L'éditeur fournit son propre désinstalleur (« {name} ») dans le même dossier : il est souvent plus complet."
        ));
    }
    Ok(UninstallPlan::new_mac(
        item,
        UninstallMethod::Trash,
        "NSFileManager.trashItem".to_string(),
        vec![app.to_string_lossy().into_owned()],
        warnings,
    ))
}

/// Identifiant de bundle du client Steam.
const STEAM_BUNDLE_ID: &str = "com.valvesoftware.steam";

/// Plan d'un jeu Steam (MOK-50) : Steam reçoit la demande et la confirme dans sa fenêtre.
/// L'adresse est confiée à Steam nommément, jamais à une autre application.
pub fn build_steam_plan(item: &InstalledItem, app_id: u32) -> Result<UninstallPlan, String> {
    if system_app_presence(STEAM_BUNDLE_ID) != AppPresence::Present {
        return Err("Client Steam introuvable sur ce Mac.".to_string());
    }
    let mut plan = UninstallPlan::new_mac(
        item,
        UninstallMethod::SteamUri,
        "/usr/bin/open".to_string(),
        steam_open_args(app_id).to_vec(),
        vec!["Steam va s'ouvrir et demander confirmation : le jeu n'est retiré qu'après votre accord dans Steam, puis il faut actualiser la liste.".to_string()],
    );
    plan.is_steam_uri = true;
    Ok(plan)
}

fn steam_open_args(app_id: u32) -> [String; 3] {
    [
        "-b".to_string(),
        STEAM_BUNDLE_ID.to_string(),
        format!("steam://uninstall/{app_id}"),
    ]
}

fn open_steam(uri: &str) -> Result<(), String> {
    let app_id: u32 = uri
        .strip_prefix("steam://uninstall/")
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| "Adresse Steam invalide.".to_string())?;
    let status = std::process::Command::new("/usr/bin/open")
        .args(steam_open_args(app_id))
        .current_dir("/")
        .status()
        .map_err(|e| format!("Impossible d'ouvrir Steam : {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("Impossible d'ouvrir Steam.".to_string())
    }
}

/// Exécute un plan construit par [`build_plan`], en refaisant les vérifications.
pub fn execute_plan(plan: &UninstallPlan) -> Result<(), String> {
    let target = plan
        .args
        .last()
        .ok_or_else(|| "Plan de désinstallation incomplet.".to_string())?;
    match plan.method {
        UninstallMethod::Trash => {
            let app = check_removable_app(Path::new(target), &default_application_roots())?;
            move_to_trash(&app).map(drop)
        }
        UninstallMethod::Brew => uninstall_cask(target),
        UninstallMethod::SteamUri => open_steam(target),
        _ => Err("Méthode de désinstallation non prise en charge sur macOS.".to_string()),
    }
}

/// Vérifie qu'un `.app` peut partir à la Corbeille et rend son chemin réel.
fn check_removable_app(app: &Path, roots: &[PathBuf]) -> Result<PathBuf, String> {
    if !is_app_bundle(app) {
        return Err("Application introuvable, ou protégée par macOS.".to_string());
    }
    let canonical = fs::canonicalize(app)
        .map_err(|_| "Impossible de résoudre l'emplacement de l'application.".to_string())?;
    let allowed = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .any(|root| canonical != root && canonical.starts_with(&root));
    if !allowed {
        return Err(
            "Désinstallation refusée : l'application n'est pas dans un dossier Applications."
                .to_string(),
        );
    }
    let restricted =
        fs::symlink_metadata(&canonical).map_or(true, |meta| meta.st_flags() & SF_RESTRICTED != 0);
    if restricted {
        return Err(
            "Désinstallation refusée : cette application est protégée par macOS.".to_string(),
        );
    }
    ensure_not_running(&canonical)?;
    Ok(canonical)
}

/// Refuse si un programme situé dans le bundle est en cours d'exécution (application, agent
/// de barre de menus ou service auxiliaire).
fn ensure_not_running(app: &Path) -> Result<(), String> {
    let mut system =
        System::new().map_err(|e| format!("Liste des programmes ouverts indisponible : {e}"))?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::Always),
    );
    if system.processes().is_empty() {
        return Err("Liste des programmes ouverts indisponible.".to_string());
    }
    let running = system
        .processes()
        .values()
        .filter_map(|process| process.exe())
        .any(|exe| exe.starts_with(app));
    if running {
        return Err(
            "Cette application est ouverte : quittez-la (y compris dans la barre des menus), puis réessayez."
                .to_string(),
        );
    }
    Ok(())
}

/// Désinstalleur fourni par l'éditeur à côté de l'application (`/Applications/X/Uninstall X.app`).
fn vendor_uninstaller(app: &Path) -> Option<String> {
    let folder = app.parent()?;
    if default_application_roots()
        .iter()
        .any(|root| root == folder)
    {
        return None;
    }
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .find(|name| {
            let lower = name.to_lowercase();
            lower.ends_with(".app")
                && (lower.contains("uninstall") || lower.contains("désinstall"))
                && app.file_name().and_then(|n| n.to_str()) != Some(name)
        })
}

/// Déplace un élément déjà validé vers la Corbeille, vérifie le résultat et rend son nouvel
/// emplacement. macOS refuse de lui-même sur un volume sans Corbeille : rien n'est alors supprimé.
pub fn move_to_trash(path: &Path) -> Result<PathBuf, String> {
    let raw = path
        .to_str()
        .ok_or_else(|| "Chemin non UTF-8 refusé.".to_string())?;
    let trashed = autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(raw));
        let mut result: Option<Retained<NSURL>> = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut result))
            .map_err(|err| {
                if err.code() == NO_PERMISSION_CODE {
                    "macOS a refusé le déplacement. Autorisez Mokuro dans Réglages Système > Confidentialité et sécurité > Gestion des apps, ou glissez l'élément dans la Corbeille depuis le Finder.".to_string()
                } else {
                    format!("Mise à la Corbeille impossible : {}", err.localizedDescription())
                }
            })?;
        Ok::<_, String>(
            result
                .and_then(|url| url.path())
                .map(|path| PathBuf::from(path.to_string())),
        )
    })?;

    if fs::symlink_metadata(path).is_ok() {
        return Err("L'élément est toujours à sa place après la mise à la Corbeille.".to_string());
    }
    trashed
        .filter(|target| is_in_trash(target))
        // Sans accès complet au disque, la Corbeille peut être illisible : seul « introuvable » compte.
        .filter(|target| {
            !fs::symlink_metadata(target).is_err_and(|e| e.kind() == ErrorKind::NotFound)
        })
        .ok_or_else(|| {
            "L'élément a été déplacé, mais Mokuro ne le retrouve pas dans la Corbeille : vérifiez-la dans le Finder."
                .to_string()
        })
}

/// Corbeille du dossier personnel (`~/.Trash`) ou d'un autre volume (`/Volumes/X/.Trashes/501`).
pub fn is_in_trash(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str() == ".Trash" || part.as_os_str() == ".Trashes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SizeSource;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("mokuro_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn make_app(root: &Path, name: &str) -> PathBuf {
        let app = root.join(name);
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        app
    }

    fn item(source: ItemSource, location: &str, uninstall: &str) -> InstalledItem {
        InstalledItem {
            id: "mac:io.nebula.editor".to_string(),
            name: "Nebula Editor".to_string(),
            kind: crate::models::ItemKind::Program,
            source,
            publisher: None,
            version: None,
            install_location: Some(location.to_string()),
            drive: None,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            version_date: None,
            last_used_at: None,
            uninstall_string: Some(uninstall.to_string()),
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: Default::default(),
            startup_entries: Vec::new(),
        }
    }

    /// Seuls les refus sont exécutés : une adresse valide ouvrirait réellement Steam.
    #[test]
    fn steam_uninstall_targets_steam_with_a_numeric_id_only() {
        assert_eq!(
            steam_open_args(620),
            ["-b", "com.valvesoftware.steam", "steam://uninstall/620"]
        );
        for uri in [
            "steam://uninstall/",
            "steam://uninstall/620/../x",
            "steam://run/620",
            "https://example.com",
        ] {
            assert!(open_steam(uri).is_err(), "{uri}");
        }
    }

    #[test]
    fn trashed_app_leaves_its_folder_and_can_be_restored() {
        let root = temp_root("trash");
        let app = make_app(&root, &format!("MokuroTest-{}.app", std::process::id()));
        fs::write(app.join("Contents/marker"), b"intact").unwrap();

        let trashed = move_to_trash(&app).unwrap();
        assert!(!app.exists() && is_in_trash(&trashed));

        // Restauration, qui nettoie aussi la vraie Corbeille.
        fs::rename(&trashed, &app).unwrap();
        assert_eq!(fs::read(app.join("Contents/marker")).unwrap(), b"intact");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_closed_apps_inside_an_applications_folder_are_removable() {
        let root = temp_root("removable");
        let apps = root.join("Applications");
        let inside = make_app(&apps, "Dedans.app");
        let outside = make_app(&root, "Dehors.app");
        std::os::unix::fs::symlink(&outside, apps.join("Lien.app")).unwrap();
        let roots = [apps.clone()];

        assert!(check_removable_app(&inside, &roots).is_ok());
        for refused in [
            &outside,
            &apps,
            &apps.join("Lien.app"),
            &apps.join("../Dehors.app"),
        ] {
            assert!(check_removable_app(refused, &roots).is_err(), "{refused:?}");
        }
        let system = Path::new("/System/Applications/Calculator.app");
        assert!(check_removable_app(system, &[PathBuf::from("/System/Applications")]).is_err());

        // Le programme de test, ouvert par définition, bloque la suppression de son dossier.
        let exe = fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        assert!(ensure_not_running(exe.parent().unwrap()).is_err());
        assert!(ensure_not_running(&inside).is_ok());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_rejects_tampered_location_and_brew_names() {
        let mismatch = item(
            ItemSource::MacApp,
            "/Applications/A.app",
            "trash:/Applications/B.app",
        );
        assert!(build_plan(&mismatch).is_err());
        for bad in ["--zap", "a b", "../x", ""] {
            let cask = item(
                ItemSource::HomebrewCask,
                "/Applications/A.app",
                &format!("{BREW_CASK_UNINSTALL_PREFIX}{bad}"),
            );
            assert!(build_plan(&cask).is_err(), "{bad}");
        }
    }
}
