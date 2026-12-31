//! Éléments de démarrage macOS (MOK-51), en lecture seule et sans mot de passe administrateur.
//!
//! - Agents et démons `launchd` : plist de `~/Library/LaunchAgents`, `/Library/LaunchAgents` et
//!   `/Library/LaunchDaemons` ;
//! - état réel activé / désactivé : `launchctl print-disabled`.
//!
//! Limite : les éléments d'ouverture modernes (`SMAppService`, réglage « Ouverture ») ne se lisent
//! qu'avec `sfltool dumpbtm`, qui exige un administrateur. Mokuro ne l'appelle pas et l'interface
//! signale cette limite.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::fs_guard::is_safe_scannable_dir;
use crate::mac_leftovers::{is_same_or_child, item_bundle_id, vendor_prefix};
use crate::models::{InstalledItem, StartupEntry, StartupImpact};
use crate::startup::RawStartupSignal;

const MAX_PLIST_BYTES: u64 = 256 * 1024;
const MAX_PLISTS_PER_DIR: usize = 500;
const LAUNCHCTL_TIMEOUT: Duration = Duration::from_secs(5);

/// Dossiers des programmes du système : un agent qui les lance (`/bin/sh script`) appartient au
/// script passé en argument.
const SYSTEM_PROGRAM_DIRS: &[&str] = &["/bin/", "/sbin/", "/usr/bin/", "/usr/sbin/"];

/// Agents et démons installés par des programmes, avec leur état réel.
pub fn collect_signals() -> Vec<RawStartupSignal> {
    let mut signals = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let user_disabled = std::fs::metadata(&home)
            .map(|meta| disabled_overrides(&format!("gui/{}", meta.uid())))
            .unwrap_or_default();
        for (dir, source) in [
            (home.join("Library/LaunchAgents"), "launch_agent_user"),
            (PathBuf::from("/Library/LaunchAgents"), "launch_agent"),
        ] {
            collect_dir(&dir, source, &user_disabled, &mut signals);
        }
    }
    collect_dir(
        Path::new("/Library/LaunchDaemons"),
        "launch_daemon",
        &disabled_overrides("system"),
        &mut signals,
    );
    signals
}

/// Étiquettes dont l'état a été changé, avec `true` pour « désactivé ». Vide si `launchctl` échoue :
/// la clé `Disabled` du plist fait alors foi.
fn disabled_overrides(domain: &str) -> HashMap<String, bool> {
    let Ok(mut child) = Command::new("/bin/launchctl")
        .args(["print-disabled", domain])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return HashMap::new();
    };
    let (sender, receiver) = mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes);
            let _ = sender.send(bytes);
        });
    }
    let output = receiver.recv_timeout(LAUNCHCTL_TIMEOUT);
    if output.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    parse_disabled_overrides(&String::from_utf8_lossy(&output.unwrap_or_default()))
}

/// Lignes `"label" => disabled` (ou `=> true` sur les anciens macOS).
fn parse_disabled_overrides(text: &str) -> HashMap<String, bool> {
    text.lines()
        .filter_map(|line| {
            let (label, state) = line.trim().split_once("=>")?;
            let label = label.trim().strip_prefix('"')?.strip_suffix('"')?;
            let disabled = match state.trim() {
                "disabled" | "true" => true,
                "enabled" | "false" => false,
                _ => return None,
            };
            Some((label.to_string(), disabled))
        })
        .collect()
}

fn collect_dir(
    dir: &Path,
    source: &'static str,
    disabled: &HashMap<String, bool>,
    signals: &mut Vec<RawStartupSignal>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(MAX_PLISTS_PER_DIR) {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "plist") {
            continue;
        }
        // `metadata` suit les liens : `brew services` a longtemps posé ici des liens symboliques.
        if !std::fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= MAX_PLIST_BYTES)
        {
            continue;
        }
        if let Some(signal) = plist::Value::from_file(&path)
            .ok()
            .and_then(|value| parse_job(&value, source, disabled))
        {
            signals.push(signal);
        }
    }
}

/// Un plist `launchd`. Les fichiers vidés par un programme (Google laisse les siens) sont ignorés.
fn parse_job(
    value: &plist::Value,
    source: &'static str,
    disabled: &HashMap<String, bool>,
) -> Option<RawStartupSignal> {
    let dict = value.as_dictionary()?;
    let text = |key: &str| dict.get(key).and_then(plist::Value::as_string);
    let flag = |key: &str| dict.get(key).and_then(plist::Value::as_boolean);

    let label = text("Label").map(str::trim).filter(|l| !l.is_empty())?;
    let arguments: Vec<&str> = dict
        .get("ProgramArguments")
        .and_then(plist::Value::as_array)
        .map(|args| args.iter().filter_map(plist::Value::as_string).collect())
        .unwrap_or_default();
    let program = text("Program").or_else(|| arguments.first().copied())?;

    let script = SYSTEM_PROGRAM_DIRS
        .iter()
        .any(|dir| program.starts_with(dir))
        .then(|| {
            arguments
                .iter()
                .skip(1)
                .find(|a| a.starts_with('/') && !a.contains(char::is_whitespace))
        })
        .flatten();
    // Les autres arguments ne sont pas repris : ils peuvent contenir un jeton ou un mot de passe.
    let command = match script {
        Some(script) => format!("{program} {script}"),
        None => program.to_string(),
    };
    let target = Path::new(script.copied().unwrap_or(program));
    // Le chemin réel rattache `/opt/homebrew/opt/<x>` à la formule de la Cellar.
    let executable_path = target.is_absolute().then(|| {
        std::fs::canonicalize(target)
            .unwrap_or_else(|_| target.to_path_buf())
            .to_string_lossy()
            .into_owned()
    });

    // `KeepAlive` peut être un dictionnaire de conditions : seul `true` relance d'office.
    let at_load = flag("RunAtLoad").unwrap_or(false) || flag("KeepAlive").unwrap_or(false);
    let is_disabled = disabled
        .get(label)
        .copied()
        .unwrap_or_else(|| flag("Disabled").unwrap_or(false));

    let bundle_ids = match dict.get("AssociatedBundleIdentifiers") {
        Some(plist::Value::String(id)) => vec![id.to_ascii_lowercase()],
        Some(plist::Value::Array(ids)) => ids
            .iter()
            .filter_map(plist::Value::as_string)
            .map(str::to_ascii_lowercase)
            .collect(),
        _ => Vec::new(),
    };

    Some(RawStartupSignal {
        name: label.to_string(),
        source,
        command,
        executable_path,
        enabled: !is_disabled,
        on_demand: !at_load,
        bundle_ids,
    })
}

/// Éléments de l'inventaire auxquels rattacher un agent. Le second membre est vrai quand l'agent
/// n'est relié que par l'éditeur (mise à jour commune à plusieurs applications).
fn owners(
    signal: &RawStartupSignal,
    locations: &[Option<String>],
    ids: &[Option<String>],
) -> (Vec<usize>, bool) {
    // 1. Le programme lancé est dans l'application : le dossier le plus précis l'emporte.
    if let Some(exe) = signal.executable_path.as_deref() {
        let exe = exe.to_lowercase();
        let holders: Vec<(usize, usize)> = locations
            .iter()
            .enumerate()
            .filter_map(|(i, loc)| {
                let loc = loc.as_deref()?;
                exe.strip_prefix(loc)
                    .is_some_and(|rest| rest.starts_with('/'))
                    .then_some((i, loc.len()))
            })
            .collect();
        if let Some(longest) = holders.iter().map(|(_, len)| *len).max() {
            let holders = holders.into_iter().filter(|(_, len)| *len == longest);
            return (holders.map(|(i, _)| i).collect(), false);
        }
    }

    let matching = |test: &dyn Fn(&str) -> bool| -> Vec<usize> {
        ids.iter()
            .enumerate()
            .filter(|(_, id)| id.as_deref().is_some_and(test))
            .map(|(i, _)| i)
            .collect()
    };
    // 2. L'agent nomme son application, ou son étiquette prolonge l'identifiant de celle-ci.
    let label = signal.name.to_ascii_lowercase();
    let named = matching(&|id| signal.bundle_ids.iter().any(|b| b == id));
    if !named.is_empty() {
        return (named, false);
    }
    let labelled = matching(&|id| is_same_or_child(&label, id));
    if !labelled.is_empty() {
        return (labelled, false);
    }
    // 3. Même éditeur. Avec une seule application de cet éditeur, l'agent est à elle.
    let Some(vendor) = vendor_prefix(&label).filter(|v| *v != "com.apple") else {
        return (Vec::new(), false);
    };
    let same_vendor = matching(&|id| vendor_prefix(id) == Some(vendor));
    let shared = same_vendor.len() > 1;
    (same_vendor, shared)
}

/// Renseigne `startup_entries` et `startup_impact`. Un agent à la demande ou commun à un éditeur est
/// affiché, mais ne fait pas dire de l'application qu'elle s'ouvre au démarrage.
pub fn enrich_items(items: &mut [InstalledItem], signals: &[RawStartupSignal]) {
    if signals.is_empty() {
        return;
    }
    let locations: Vec<Option<String>> = items
        .iter()
        .map(|item| {
            item.install_location
                .as_deref()
                .filter(|loc| is_safe_scannable_dir(loc))
                .map(|loc| loc.trim_end_matches('/').to_lowercase())
        })
        .collect();
    let ids: Vec<Option<String>> = items.iter().map(item_bundle_id).collect();

    let mut seen = HashSet::new();
    for signal in signals {
        let (indexes, shared) = owners(signal, &locations, &ids);
        for index in indexes {
            if seen.insert((index, signal.source, signal.name.as_str())) {
                items[index].startup_entries.push(StartupEntry {
                    name: signal.name.clone(),
                    source: signal.source.to_string(),
                    command: signal.command.clone(),
                    enabled: signal.enabled,
                    on_demand: signal.on_demand,
                    shared,
                });
            }
        }
    }
    for item in items.iter_mut() {
        let mut at_startup = item
            .startup_entries
            .iter()
            .filter(|e| !e.on_demand && !e.shared)
            .peekable();
        if at_startup.peek().is_some() {
            item.startup_impact = if at_startup.any(|e| e.enabled) {
                StartupImpact::Active
            } else {
                StartupImpact::Disabled
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ItemKind, ItemSource, SizeSource};

    fn job(body: &str, disabled: &HashMap<String, bool>) -> Option<RawStartupSignal> {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>{body}</dict></plist>"#
        );
        let value = plist::Value::from_reader_xml(xml.as_bytes()).expect("plist valide");
        parse_job(&value, "launch_agent", disabled)
    }

    fn app(bundle_id: &str, location: &str) -> InstalledItem {
        InstalledItem {
            id: format!("mac:{bundle_id}"),
            name: bundle_id.to_string(),
            kind: ItemKind::Program,
            source: ItemSource::MacApp,
            publisher: None,
            version: None,
            install_location: Some(location.to_string()),
            drive: None,
            size_bytes: None,
            size_source: SizeSource::Unknown,
            install_date: None,
            version_date: None,
            last_used_at: None,
            uninstall_string: None,
            display_icon: None,
            icon_cache_path: None,
            steam_app_id: None,
            startup_impact: StartupImpact::None,
            startup_entries: Vec::new(),
        }
    }

    #[test]
    fn reads_launchctl_overrides_in_both_formats() {
        let parsed = parse_disabled_overrides(
            "disabled services = {\n\t\"com.acme.sync\" => disabled\n\t\"com.acme.menu\" => enabled\n\t\"com.old.a\" => true\n\t\"com.old.b\" => false\n\tbruit\n}",
        );
        assert_eq!(parsed.len(), 4);
        assert!(parsed["com.acme.sync"] && parsed["com.old.a"]);
        assert!(!parsed["com.acme.menu"] && !parsed["com.old.b"]);
    }

    #[test]
    fn parses_jobs_and_prefers_launchctl_state() {
        let none = HashMap::new();
        let body = "<key>Label</key><string>com.acme.sync</string>\
            <key>ProgramArguments</key><array><string>/Applications/Acme.app/Contents/MacOS/sync</string><string>--token=secret</string></array>\
            <key>RunAtLoad</key><true/><key>Disabled</key><true/>";
        let signal = job(body, &none).expect("agent lu");
        assert!(!signal.enabled && !signal.on_demand);
        assert!(!signal.command.contains("secret"));

        let overrides = HashMap::from([("com.acme.sync".to_string(), false)]);
        assert!(job(body, &overrides).expect("agent lu").enabled);

        let scheduled = "<key>Label</key><string>com.acme.wake</string>\
            <key>Program</key><string>/bin/sh</string>\
            <key>ProgramArguments</key><array><string>/bin/sh</string><string>-e</string><string>/Applications/Acme.app/wake.sh</string></array>\
            <key>StartInterval</key><integer>3600</integer>\
            <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>";
        let signal = job(scheduled, &none).expect("agent lu");
        assert!(signal.on_demand && signal.enabled);
        assert_eq!(
            signal.executable_path.as_deref(),
            Some("/Applications/Acme.app/wake.sh")
        );

        // Fichier vidé par son programme.
        assert!(job("", &none).is_none());
    }

    #[test]
    fn reads_plists_from_a_folder_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("mokuro_launchd_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dossier");
        let plist = r#"<plist version="1.0"><dict><key>Label</key><string>com.acme.a</string><key>Program</key><string>/opt/acme</string></dict></plist>"#;
        std::fs::write(dir.join("a.plist"), plist).expect("plist");
        std::fs::write(dir.join("b.plist"), "illisible").expect("plist");
        std::fs::write(dir.join("c.txt"), plist).expect("texte");
        let mut signals = Vec::new();
        collect_dir(&dir, "launch_daemon", &HashMap::new(), &mut signals);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].source, "launch_daemon");
    }

    #[test]
    fn attaches_jobs_by_path_identifier_then_vendor() {
        let signal = |name: &str, exe: &str, bundle: Option<&str>, on_demand| RawStartupSignal {
            name: name.to_string(),
            source: "launch_agent",
            command: exe.to_string(),
            executable_path: Some(exe.to_string()),
            enabled: true,
            on_demand,
            bundle_ids: bundle.map(str::to_string).into_iter().collect(),
        };
        let mut items = vec![
            app("com.acme.editor", "/Applications/Acme Editor.app"),
            app("com.acme.viewer", "/Applications/Acme Viewer.app"),
            app("com.solo.desktop", "/Applications/Solo.app"),
            app("org.other.app", "/Applications/Acme Editor.app.old"),
        ];
        let helper = "/Library/PrivilegedHelperTools/helper";
        enrich_items(
            &mut items,
            &[
                signal(
                    "x.path",
                    "/Applications/Acme Editor.app/Contents/MacOS/a",
                    None,
                    false,
                ),
                signal("com.acme.viewer.agent", helper, None, true),
                signal("com.acme.update", helper, None, false),
                signal("com.solo.vmnetd", helper, None, false),
                signal("zz.socket", helper, Some("org.other.app"), false),
                signal("com.unknown.tool", helper, None, false),
            ],
        );
        let names = |i: usize| -> Vec<(&str, bool)> {
            let entries = &items[i].startup_entries;
            entries
                .iter()
                .map(|e| (e.name.as_str(), e.shared))
                .collect()
        };
        assert_eq!(names(0), [("x.path", false), ("com.acme.update", true)]);
        assert_eq!(
            names(1),
            [("com.acme.viewer.agent", false), ("com.acme.update", true)]
        );
        assert_eq!(names(2), [("com.solo.vmnetd", false)]);
        assert_eq!(names(3), [("zz.socket", false)]);
        assert_eq!(items[0].startup_impact, StartupImpact::Active);
        // À la demande ou commun à l'éditeur : pas « actif au démarrage ».
        assert_eq!(items[1].startup_impact, StartupImpact::None);
        assert_eq!(items[2].startup_impact, StartupImpact::Active);
    }
}
