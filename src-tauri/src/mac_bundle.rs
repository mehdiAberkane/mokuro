//! Icône et dernière utilisation d'une application macOS (MOK-53), par les API du système.
//!
//! Seul le chemin du `.app` est transmis à macOS : aucun chemin lu dans un `Info.plist` n'est
//! ouvert par Mokuro.

use std::io::Cursor;
use std::path::Path;

use image::ImageFormat;
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
use objc2_foundation::{
    NSDate, NSDictionary, NSMetadataItem, NSMetadataItemLastUsedDateKey, NSNumber, NSPoint, NSRect,
    NSSize, NSString, NSURL,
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
