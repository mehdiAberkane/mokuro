//! Icône et dernière utilisation d'une application macOS (MOK-53), par les API du système.
//!
//! Seul le chemin du `.app` est transmis à macOS : aucun chemin lu dans un `Info.plist` n'est
//! ouvert par Mokuro.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::ImageFormat;
use objc2::AnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
use objc2_foundation::{
    NSDate, NSDictionary, NSMetadataItem, NSMetadataItemLastUsedDateKey, NSNumber, NSPoint, NSRect,
    NSSize, NSString, NSURL, NSURLAddedToDirectoryDateKey,
};

use crate::fs_guard::{is_safe_scannable_dir, should_skip_entry_metadata};

/// Vrai pour un vrai dossier `.app` (ni lien symbolique, ni élément resté dans iCloud).
pub fn is_app_bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        && path.to_str().is_some_and(is_safe_scannable_dir)
        && std::fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_dir() && !should_skip_entry_metadata(&meta))
}

/// Dernière ouverture connue de Spotlight, en secondes Unix. `None` si l'application n'a jamais
/// été ouverte ou si le volume n'est pas indexé.
///
/// Hors index, macOS renvoie la date du dossier comme date d'utilisation, mais sans compteur
/// d'ouvertures : une date n'est donc retenue que si ce compteur existe.
pub fn last_used_unix_secs(bundle: &Path) -> Option<u64> {
    if !is_app_bundle(bundle) {
        return None;
    }
    let path = bundle.to_str()?;
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let item = NSMetadataItem::initWithURL(NSMetadataItem::alloc(), &url)?;
        let use_count = item
            .valueForAttribute(&NSString::from_str("kMDItemUseCount"))?
            .downcast::<NSNumber>()
            .ok()?;
        if use_count.integerValue() <= 0 {
            return None;
        }
        // SAFETY : constante du framework Foundation, initialisée à son chargement.
        let key = unsafe { NSMetadataItemLastUsedDateKey };
        let date = item.valueForAttribute(key)?.downcast::<NSDate>().ok()?;
        let secs = date.timeIntervalSince1970();
        (secs.is_finite() && secs > 0.0).then_some(secs as u64)
    })
}

/// Date d'arrivée du `.app` dans son dossier, la « Date d'ajout » du Finder. Lue dans le système
/// de fichiers : ne dépend pas de Spotlight.
pub fn added_unix_secs(bundle: &Path) -> Option<u64> {
    let path = bundle.to_str()?;
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let mut value: Option<Retained<AnyObject>> = None;
        // SAFETY : clé du framework Foundation ; `value` reçoit un objet retenu ou `nil`.
        unsafe { url.getResourceValue_forKey_error(&mut value, NSURLAddedToDirectoryDateKey) }
            .ok()?;
        let secs = value?.downcast::<NSDate>().ok()?.timeIntervalSince1970();
        (secs.is_finite() && secs > 0.0).then_some(secs as u64)
    })
}

/// Identifiant App Store connu de Spotlight, pour les applications du Mac App Store.
pub fn app_store_id(bundle: &Path) -> Option<u64> {
    if !is_app_bundle(bundle) {
        return None;
    }
    let path = bundle.to_str()?;
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let id = NSMetadataItem::initWithURL(NSMetadataItem::alloc(), &url)?
            .valueForAttribute(&NSString::from_str("kMDItemAppStoreAdamID"))?
            .downcast::<NSNumber>()
            .ok()?;
        u64::try_from(id.longLongValue()).ok().filter(|id| *id > 0)
    })
}

/// Le `.app` d'un élément de l'inventaire. Un jeu de launcher est un dossier qui contient son
/// `.app` (`steamapps/common/<jeu>/<jeu>.app`) ; les autres éléments sont eux-mêmes le `.app`.
pub fn app_of_item(item_id: &str, location: &Path) -> Option<PathBuf> {
    if is_app_bundle(location) {
        return Some(location.to_path_buf());
    }
    if !(item_id.starts_with("steam:") || item_id.starts_with("launcher:"))
        || !location.to_str().is_some_and(is_safe_scannable_dir)
    {
        return None;
    }
    let mut apps: Vec<PathBuf> = std::fs::read_dir(location)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_app_bundle(path))
        .collect();
    apps.sort();
    let folder = location.file_name().map(|n| n.to_ascii_lowercase());
    let same_name = apps
        .iter()
        .position(|app| app.file_stem().map(|n| n.to_ascii_lowercase()) == folder);
    match same_name {
        Some(index) => Some(apps.swap_remove(index)),
        None => apps.into_iter().next(),
    }
}

/// Icône affichée par le Finder, en PNG d'au plus `side_px` pixels de côté. macOS lit aussi bien
/// un `.icns` qu'un catalogue `Assets.car`.
pub fn icon_png(bundle: &Path, side_px: u32) -> Option<Vec<u8>> {
    if !is_app_bundle(bundle) {
        return None;
    }
    let path = bundle.to_str()?;
    let png = autoreleasepool(|_| {
        let icon = NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path));
        let side = f64::from(side_px);
        let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side));
        // SAFETY : `rect` vit pendant tout l'appel ; contexte et options sont facultatifs.
        let image = unsafe { icon.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
        let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
        // SAFETY : dictionnaire d'options vide, donc sans valeur d'un type inattendu.
        let data = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }?;
        Some(data.to_vec())
    })?;

    // macOS rend la représentation la plus proche, souvent plus grande que demandé.
    let decoded = image::load_from_memory_with_format(&png, ImageFormat::Png).ok()?;
    if decoded.width().max(decoded.height()) <= side_px {
        return Some(png);
    }
    let mut out = Vec::new();
    decoded
        .resize(side_px, side_px, image::imageops::FilterType::Triangle)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_the_app_inside_a_launcher_game_folder_only() {
        let root = std::env::temp_dir().join(format!("mokuro_game_app_{}", std::process::id()));
        let game = root.join("Nebula Drift");
        for app in ["Crash Reporter.app", "nebula drift.app"] {
            fs::create_dir_all(game.join(app)).unwrap();
        }
        let expected = game.join("nebula drift.app");
        assert_eq!(app_of_item("steam:1", &game), Some(expected.clone()));
        assert_eq!(app_of_item("launcher:gog:1", &expected), Some(expected));
        assert_eq!(app_of_item("portable:x", &game), None);
        assert_eq!(app_of_item("steam:1", Path::new("/Applications")), None);
        let _ = fs::remove_dir_all(&root);
    }

    fn temp_root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("mokuro_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn only_real_app_folders_are_queried() {
        let root = temp_root("bundle_guard");
        let app = root.join("Vraie.app");
        fs::create_dir_all(app.join("Contents")).unwrap();
        fs::create_dir_all(root.join("Dossier")).unwrap();
        fs::write(root.join("Fichier.app"), b"x").unwrap();
        std::os::unix::fs::symlink(&app, root.join("Lien.app")).unwrap();

        assert!(is_app_bundle(&app));
        for refused in ["Dossier", "Fichier.app", "Lien.app", "Absente.app"] {
            assert!(!is_app_bundle(&root.join(refused)), "{refused}");
        }
        assert!(!is_app_bundle(Path::new(
            "/System/Applications/Calculator.app"
        )));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn app_never_opened_has_no_date_but_gets_a_readable_icon() {
        let root = temp_root("bundle_new");
        let app = root.join("Neuve.app");
        fs::create_dir_all(app.join("Contents")).unwrap();

        // Dossier non indexé : macOS fournit une date trompeuse, qui doit être écartée.
        assert_eq!(last_used_unix_secs(&app), None);
        let png = icon_png(&app, 96).expect("icône générique");
        let icon = image::load_from_memory(&png).unwrap();
        assert!(icon.width() > 0 && icon.width().max(icon.height()) <= 96);
        let _ = fs::remove_dir_all(&root);
    }
}
