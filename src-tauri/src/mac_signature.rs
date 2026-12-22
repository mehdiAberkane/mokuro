//! Signature de code et notarisation des applications macOS (MOK-59), avec `/usr/bin/codesign`.
//!
//! - lancé sans shell, sur un `.app` déjà validé, avec délai maximal et annulation ;
//! - hors ligne par défaut : la révocation du certificat n'est pas contrôlée et l'interface le dit.
//!   La recherche en ligne d'un ticket de notarisation n'a lieu qu'à la demande ;
//! - sans `--strict` : cette option refuse des applications saines pour une simple étiquette posée
//!   par le Finder.
//!
//! La provenance vient d'exigences évaluées par macOS (chaîne de certificats d'Apple), jamais du
//! nom écrit dans la signature : un certificat fabriqué peut porter n'importe quel nom.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use crate::mac_bundle::{app_of_item, is_app_bundle};
use crate::models::InstalledItem;
use crate::security_updates::{AuthenticodeInfo, MacDistribution, MacSignature, SignatureStatus};

const VERIFY_TIMEOUT: Duration = Duration::from_secs(300);
const READ_TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(40);

const APPLE: &str = "anchor apple";
const APP_STORE: &str =
    "anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.9] exists";
const DEVELOPER_ID: &str = "anchor apple generic \
    and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
    and certificate leaf[field.1.2.840.113635.100.6.1.13] exists";
const NOTARIZED: &str = "notarized";

/// Vérification en cours : une seule à la fois, la fiche affichée.
type Running = (String, Arc<AtomicBool>);
static RUNNING: LazyLock<Mutex<Option<Running>>> = LazyLock::new(|| Mutex::new(None));

/// Déclare une vérification et annule la précédente.
fn begin(item_id: &str) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, previous)) = running.replace((item_id.to_string(), Arc::clone(&cancel))) {
        previous.store(true, Ordering::Relaxed);
    }
    cancel
}

/// Annule la vérification de cet élément si c'est elle qui tourne.
pub fn cancel(item_id: &str) {
    let running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, cancel)) = running.as_ref()
        && id == item_id
    {
        cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Stop {
    Cancelled,
    TimedOut,
    Failed,
}

/// Lance `codesign` et rend `(succès, message)` ; ses réponses sont écrites sur la sortie d'erreur.
fn codesign(
    args: &[&str],
    app: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<(bool, String), Stop> {
    let mut child = Command::new("/usr/bin/codesign")
        .args(args)
        .arg(app)
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Stop::Failed)?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = stderr {
            let _ = pipe.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let started = Instant::now();
    let stop = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok((status.success(), reader.join().unwrap_or_default()));
            }
            Ok(None) if cancel.load(Ordering::Relaxed) => break Stop::Cancelled,
            Ok(None) if started.elapsed() >= timeout => break Stop::TimedOut,
            Ok(None) => std::thread::sleep(POLL),
            Err(_) => break Stop::Failed,
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(stop)
}

/// Vrai si le programme principal remplit une exigence. Les ressources ne sont pas relues : elles
/// l'ont déjà été par la vérification complète.
fn meets(requirement: &str, app: &Path, online: bool, cancel: &AtomicBool) -> Result<bool, Stop> {
    let requirement = format!("-R={requirement}");
    let mut args = vec!["--verify", "--ignore-resources", requirement.as_str()];
    if online {
        args.push("--check-notarization");
    }
    codesign(&args, app, READ_TIMEOUT, cancel).map(|(ok, _)| ok)
}

/// Champs utiles de `codesign --display --verbose=2`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Display {
    authority: Option<String>,
    team_id: Option<String>,
    ad_hoc: bool,
}

fn parse_display(text: &str) -> Display {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::trim)
            .filter(|v| !v.is_empty() && *v != "not set")
            .map(str::to_string)
    };
    Display {
        authority: value("Authority="),
        team_id: value("TeamIdentifier="),
        ad_hoc: text.lines().any(|line| line.trim() == "Signature=adhoc"),
    }
}

/// `Developer ID Application: Acme Inc. (ABCDE12345)` → `Acme Inc.`
fn team_name(authority: &str) -> Option<String> {
    let name = authority.strip_prefix("Developer ID Application:")?.trim();
    let name = name
        .strip_suffix(')')
        .and_then(|n| n.rsplit_once(" ("))
        .map_or(name, |(n, _)| n)
        .trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Issue d'une vérification complète en échec.
fn classify_failure(message: &str) -> (SignatureStatus, &'static str) {
    let has = |text: &str| message.contains(text);
    if has("not signed at all") {
        (
            SignatureStatus::Unsigned,
            "Cette application n'est pas signée : rien ne prouve son origine ni son intégrité.",
        )
    } else if has("Operation not permitted")
        || has("Permission denied")
        || has("bundle format unrecognized")
        || has("No such file")
    {
        (
            SignatureStatus::Unavailable,
            "macOS n'a pas pu lire cette application en entier : signature non vérifiable.",
        )
    } else if has("CSSMERR_TP_CERT_REVOKED") {
        (
            SignatureStatus::Invalid,
            "Le certificat de signature a été révoqué.",
        )
    } else if has("a sealed resource is missing or invalid")
        || has("invalid signature")
        || has("code or signature have been modified")
    {
        (
            SignatureStatus::Invalid,
            "Des fichiers de l'application ont été ajoutés, retirés ou modifiés après sa signature.",
        )
    } else {
        (
            SignatureStatus::Invalid,
            "La vérification de la signature a échoué.",
        )
    }
}

fn describe(distribution: MacDistribution, notarized: Option<bool>) -> &'static str {
    match (distribution, notarized) {
        (MacDistribution::Apple, _) => "Application d'Apple, intacte.",
        (MacDistribution::AppStore, _) => "Application du Mac App Store, intacte.",
        (MacDistribution::DeveloperId, Some(true)) => {
            "Application intacte, d'un développeur identifié et contrôlée par Apple (notarisée)."
        }
        (MacDistribution::DeveloperId, _) => {
            "Application intacte, d'un développeur identifié. Aucune notarisation trouvée."
        }
        (MacDistribution::AdHoc, _) => {
            "Application intacte, mais signée sans identité : son auteur est inconnu d'Apple."
        }
        (MacDistribution::Other, _) => {
            "Application intacte, mais signée par un certificat qu'Apple ne reconnaît pas pour la distribution."
        }
    }
}

struct Outcome {
    status: SignatureStatus,
    signer: Option<String>,
    detail: &'static str,
    mac: Option<MacSignature>,
}

fn check_app(app: &Path, online: bool, cancel: &AtomicBool) -> Result<Outcome, Stop> {
    let (intact, message) = codesign(&["--verify", "--deep"], app, VERIFY_TIMEOUT, cancel)?;
    if !intact {
        let (status, detail) = classify_failure(&message);
        return Ok(Outcome {
            status,
            signer: None,
            detail,
            mac: None,
        });
    }
    let (_, text) = codesign(&["--display", "--verbose=2"], app, READ_TIMEOUT, cancel)?;
    let display = parse_display(&text);
    let distribution = if display.ad_hoc {
        MacDistribution::AdHoc
    } else if meets(APPLE, app, false, cancel)? {
        MacDistribution::Apple
    } else if meets(APP_STORE, app, false, cancel)? {
        MacDistribution::AppStore
    } else if meets(DEVELOPER_ID, app, false, cancel)? {
        MacDistribution::DeveloperId
    } else {
        MacDistribution::Other
    };
    // Apple et le Mac App Store ont leur propre contrôle : la notarisation ne les concerne pas.
    let notarized = (distribution == MacDistribution::DeveloperId)
        .then(|| meets(NOTARIZED, app, online, cancel))
        .transpose()?;
    let trusted = !matches!(
        distribution,
        MacDistribution::AdHoc | MacDistribution::Other
    );
    Ok(Outcome {
        status: SignatureStatus::Valid,
        signer: match distribution {
            MacDistribution::Apple => Some("Apple".to_string()),
            MacDistribution::DeveloperId => display.authority.as_deref().and_then(team_name),
            _ => None,
        },
        detail: describe(distribution, notarized),
        mac: Some(MacSignature {
            distribution,
            team_id: display.team_id.filter(|_| trusted),
            notarized,
        }),
    })
}

/// Vérifie l'application d'un élément. `Err` seulement si la vérification a été annulée.
pub fn verify_item(item: &InstalledItem, online: bool) -> Result<AuthenticodeInfo, String> {
    let unavailable = |app: Option<&Path>, detail: &'static str| AuthenticodeInfo {
        item_id: item.id.clone(),
        binary_path: app.map(|p| p.to_string_lossy().into_owned()),
        status: SignatureStatus::Unavailable,
        signer: None,
        detail: detail.to_string(),
        revocation_checked: false,
        via_catalog: false,
        mac: None,
    };
    let cancel = begin(&item.id);
    let Some(app) = item
        .install_location
        .as_deref()
        .and_then(|location| app_of_item(&item.id, Path::new(location)))
    else {
        return Ok(unavailable(
            None,
            "Seules les applications (.app) ont une signature vérifiable ici.",
        ));
    };
    match check_app(&app, online, &cancel) {
        Ok(outcome) => Ok(AuthenticodeInfo {
            status: outcome.status,
            signer: outcome.signer,
            detail: outcome.detail.to_string(),
            mac: outcome.mac,
            ..unavailable(Some(&app), "")
        }),
        Err(Stop::Cancelled) => Err("Vérification de la signature annulée.".to_string()),
        Err(Stop::TimedOut) => Ok(unavailable(
            Some(&app),
            "Vérification trop longue, interrompue au bout de 5 minutes.",
        )),
        Err(Stop::Failed) => Ok(unavailable(
            Some(&app),
            "L'outil de vérification de macOS n'a pas pu être lancé.",
        )),
    }
}

/// Nom de l'équipe Developer ID qui a signé l'application, pour compléter un éditeur manquant.
pub fn developer_name(app: &Path) -> Option<String> {
    if !is_app_bundle(app) {
        return None;
    }
    let never = AtomicBool::new(false);
    if !meets(DEVELOPER_ID, app, false, &never).ok()? {
        return None;
    }
    let (_, text) = codesign(&["--display", "--verbose=2"], app, READ_TIMEOUT, &never).ok()?;
    parse_display(&text)
        .authority
        .as_deref()
        .and_then(team_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempApp(PathBuf);

    impl TempApp {
        /// Petite application dont le programme est un script, avec une ressource.
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("mokuro_sig_{}", std::process::id()));
            let app = root.join(format!("{name}.app"));
            let contents = app.join("Contents");
            std::fs::create_dir_all(contents.join("MacOS")).expect("dossiers");
            std::fs::create_dir_all(contents.join("Resources")).expect("dossiers");
            let plist = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>run</string><key>CFBundleIdentifier</key><string>io.nebula.test</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#;
            std::fs::write(contents.join("Info.plist"), plist).expect("plist");
            std::fs::copy("/usr/bin/true", contents.join("MacOS/run")).expect("programme");
            let _ = Command::new("/usr/bin/codesign")
                .args(["--remove-signature"])
                .arg(contents.join("MacOS/run"))
                .output();
            std::fs::write(contents.join("Resources/data.txt"), "origine").expect("ressource");
            Self(app)
        }

        fn sign(&self) {
            let signed = Command::new("/usr/bin/codesign")
                .args(["--sign", "-", "--force"])
                .arg(&self.0)
                .output()
                .expect("codesign");
            assert!(signed.status.success(), "{signed:?}");
        }
    }

    impl Drop for TempApp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn check(app: &Path) -> Outcome {
        check_app(app, false, &AtomicBool::new(false))
            .unwrap_or_else(|stop| panic!("arrêt inattendu : {stop:?}"))
    }

    #[test]
    fn tells_apple_unsigned_ad_hoc_and_modified_apps_apart() {
        let apple = check(Path::new("/System/Applications/Calculator.app"));
        assert_eq!(apple.status, SignatureStatus::Valid);
        assert_eq!(apple.signer.as_deref(), Some("Apple"));
        assert_eq!(
            apple.mac.map(|m| m.distribution),
            Some(MacDistribution::Apple)
        );

        assert_eq!(
            check(&TempApp::new("Unsigned").0).status,
            SignatureStatus::Unsigned
        );

        let app = TempApp::new("Signed");
        app.sign();
        let signed = check(&app.0);
        assert_eq!(signed.status, SignatureStatus::Valid);
        assert_eq!(signed.signer, None);
        assert_eq!(
            signed.mac.map(|m| m.distribution),
            Some(MacDistribution::AdHoc)
        );

        std::fs::write(app.0.join("Contents/Resources/data.txt"), "modifié").expect("ressource");
        let modified = check(&app.0);
        assert_eq!(modified.status, SignatureStatus::Invalid);
        assert!(
            modified.detail.contains("après sa signature"),
            "{}",
            modified.detail
        );
    }

    #[test]
    fn reads_the_team_of_a_developer_id_signature() {
        // Réponse de codesign pour une application notarisée (équipe fictive).
        let display = parse_display(
            "Executable=/Applications/Nebula.app/Contents/MacOS/Nebula\nSignature size=8985\n\
             Authority=Developer ID Application: Nebula (Labs) Inc. (ABCDE12345)\n\
             Authority=Developer ID Certification Authority\nAuthority=Apple Root CA\n\
             TeamIdentifier=ABCDE12345\n",
        );
        assert!(!display.ad_hoc);
        assert_eq!(display.team_id.as_deref(), Some("ABCDE12345"));
        assert_eq!(
            display.authority.as_deref().and_then(team_name).as_deref(),
            Some("Nebula (Labs) Inc.")
        );
        assert_eq!(team_name("Apple Mac OS Application Signing"), None);
        assert_eq!(parse_display("TeamIdentifier=not set\n").team_id, None);
        assert_ne!(
            describe(MacDistribution::DeveloperId, Some(true)),
            describe(MacDistribution::DeveloperId, Some(false))
        );
    }

    #[test]
    fn unreadable_apps_are_not_called_tampered() {
        assert_eq!(
            classify_failure("X.app: Operation not permitted").0,
            SignatureStatus::Unavailable
        );
        assert_eq!(
            classify_failure("X.app: autre erreur").0,
            SignatureStatus::Invalid
        );
    }

    #[test]
    fn a_new_check_or_a_cancel_stops_the_running_one() {
        let first = begin("mac:a");
        let second = begin("mac:b");
        assert!(first.load(Ordering::Relaxed) && !second.load(Ordering::Relaxed));
        cancel("mac:a");
        assert!(!second.load(Ordering::Relaxed));
        cancel("mac:b");
        let app = Path::new("/System/Applications/Calculator.app");
        assert_eq!(check_app(app, false, &second).err(), Some(Stop::Cancelled));
    }
}
