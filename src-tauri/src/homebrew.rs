//! Homebrew (macOS, MOK-49) : inventaire des casks et formules, mises à jour.
//!
//! - `brew` est cherché à ses emplacements connus (`/opt/homebrew`, `/usr/local`), jamais via
//!   le `PATH` (minimal pour une app lancée depuis le Finder).
//! - Lectures d'inventaire avec `HOMEBREW_NO_AUTO_UPDATE=1` (pas de `brew update` caché) et
//!   délai maximal ; sur demande explicite de vérification des mises à jour (`check_updates`),
//!   `brew update` précède `brew outdated`, et `brew upgrade` autorise le rafraîchissement de
//!   l'index (MOK-135).
//! - Mise à jour : nom validé par liste blanche, passé en argument (aucun shell), délai maximal,
//!   sortie journalisée.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::mac_bundle::app_store_id;
use crate::mac_uninstall::BREW_CASK_UNINSTALL_PREFIX;
use crate::models::{
    InstalledItem, ItemKind, ItemSource, SizeSource, extract_drive, normalize_path,
};
use crate::package_manager::{PackageManager, PackageManagerKind};
use crate::reinstall_pack::{
    BrewfileEntry, BrewfileHints, CaskSuggestion, DiscoveredPackage, PackageDiscoveryReport,
};
use crate::scanners::steam::unix_secs_to_iso_date;
use crate::security_updates::{PackageUpdate, PackageUpdatesReport, PackageUpgradeResult};

/// Préfixes d'installation connus (Apple Silicon, puis Intel).
const BREW_PREFIXES: [&str; 2] = ["/opt/homebrew", "/usr/local"];
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Casks examinés par application, puis au total, pour les propositions du pack.
const MAX_CANDIDATES_PER_APP: usize = 12;
const MAX_CANDIDATES: usize = 600;
const UPGRADE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Préfixe Homebrew installé (celui qui contient `bin/brew`), s'il y en a un.
pub fn find_brew_prefix() -> Option<PathBuf> {
    BREW_PREFIXES
        .iter()
        .map(PathBuf::from)
        .find(|prefix| prefix.join("bin/brew").is_file())
}

/// Nom de formule ou de cask acceptable : `wget`, `python@3.13`, `visual-studio-code`,
/// `user/tap/outil`. Jamais d'option (`-…`), d'espace ni de métacaractère.
pub fn is_valid_brew_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed == name
        && (1..=128).contains(&name.len())
        && !name.starts_with(['-', '/', '.'])
        && !name.contains("..")
        && !name.ends_with('/')
        && name.split('/').count() <= 3
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+' | b'@' | b'/')
        })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Lance `brew` sans shell, avec un environnement maîtrisé et un délai maximal.
fn run_brew(prefix: &Path, args: &[&str], timeout: Duration) -> Result<Output, String> {
    run_brew_with_options(prefix, args, timeout, false)
}

/// Variantes d'exécution de `brew` : `allow_auto_update = false` garde `HOMEBREW_NO_AUTO_UPDATE=1`
/// pour l'inventaire et les lectures silencieuses ; `true` laisse Homebrew rafraîchir son index
/// (utilisé pour `brew upgrade`, MOK-135).
fn run_brew_with_options(
    prefix: &Path,
    args: &[&str],
    timeout: Duration,
    allow_auto_update: bool,
) -> Result<Output, String> {
    let mut cmd = Command::new(prefix.join("bin/brew"));
    cmd.args(args)
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
        .env(
            "PATH",
            format!("{}/bin:/usr/bin:/bin:/usr/sbin:/sbin", prefix.display()),
        )
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !allow_auto_update {
        cmd.env("HOMEBREW_NO_AUTO_UPDATE", "1");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Impossible de lancer Homebrew : {e}"))?;

    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "Homebrew n'a pas répondu en {} s : opération interrompue.",
                    timeout.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("Attente de Homebrew impossible : {e}")),
        }
    };
    Ok(Output {
        status,
        stdout: out_reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
    })
}

#[derive(Debug, Deserialize)]
struct BrewInfo {
    #[serde(default)]
    formulae: Vec<BrewFormula>,
    #[serde(default)]
    casks: Vec<BrewCask>,
}

#[derive(Debug, Deserialize)]
struct BrewFormula {
    name: String,
    /// `utilisateur/tap/outil` pour une formule d'un tap tiers.
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    installed: Vec<BrewFormulaInstall>,
}

#[derive(Debug, Deserialize)]
struct BrewFormulaInstall {
    version: String,
    #[serde(default)]
    time: Option<u64>,
    #[serde(default)]
    installed_on_request: bool,
}

#[derive(Debug, Deserialize)]
struct BrewCask {
    token: String,
    #[serde(default)]
    full_token: String,
    #[serde(default)]
    homepage: Option<String>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    name: Vec<String>,
    #[serde(default)]
    installed: Option<String>,
    #[serde(default)]
    installed_time: Option<u64>,
    #[serde(default)]
    artifacts: Vec<serde_json::Value>,
}

/// Emplacement du `.app` d'un cask, d'après ses artefacts (`target`, sinon `/Applications/<app>`).
fn cask_app_location(artifacts: &[serde_json::Value]) -> Option<String> {
    artifacts.iter().find_map(|artifact| {
        let app = artifact.get("app")?.as_array()?.first()?.as_str()?;
        let target = artifact
            .get("target")
            .and_then(serde_json::Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("/Applications/{app}"));
        (target.starts_with('/') && target.to_ascii_lowercase().ends_with(".app")).then_some(target)
    })
}

fn base_item(
    id: String,
    name: String,
    source: ItemSource,
    location: Option<String>,
) -> InstalledItem {
    let location = location.and_then(|l| normalize_path(&l));
    InstalledItem {
        id,
        name,
        kind: ItemKind::Program,
        source,
        publisher: None,
        version: None,
        drive: location.as_deref().and_then(extract_drive),
        install_location: location,
        size_bytes: None,
        size_source: SizeSource::Unknown,
        install_date: None,
        version_date: None,
        last_used_at: None,
        uninstall_string: None,
        display_icon: None,
        icon_cache_path: None,
        steam_app_id: None,
        startup_impact: Default::default(),
        startup_entries: Vec::new(),
    }
}

/// Convertit `brew info --json=v2 --installed` en éléments d'inventaire. Seules les formules
/// installées à la demande sont listées (pas les dépendances).
pub fn parse_brew_info(raw_json: &str, prefix: &Path) -> Result<Vec<InstalledItem>, String> {
    let info: BrewInfo = serde_json::from_str(raw_json)
        .map_err(|e| format!("Sortie de `brew info` illisible : {e}"))?;
    let mut items = Vec::new();

    for formula in info.formulae {
        if !is_valid_brew_name(&formula.name) {
            continue;
        }
        let Some(install) = formula.installed.iter().find(|i| i.installed_on_request) else {
            continue;
        };
        let location = prefix
            .join("Cellar")
            .join(&formula.name)
            .join(&install.version);
        let mut item = base_item(
            format!("brew:formula:{}", formula.name),
            formula.name.clone(),
            ItemSource::HomebrewFormula,
            Some(location.to_string_lossy().into_owned()),
        );
        item.version = Some(install.version.clone());
        item.install_date = install.time.and_then(unix_secs_to_iso_date);
        items.push(item);
    }

    for cask in info.casks {
        if !is_valid_brew_name(&cask.token) {
            continue;
        }
        let location = cask_app_location(&cask.artifacts).unwrap_or_else(|| {
            prefix
                .join("Caskroom")
                .join(&cask.token)
                .to_string_lossy()
                .into_owned()
        });
        let name = cask
            .name
            .first()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| cask.token.clone());
        let mut item = base_item(
            format!("brew:cask:{}", cask.token),
            name,
            ItemSource::HomebrewCask,
            Some(location),
        );
        item.uninstall_string = Some(format!("{BREW_CASK_UNINSTALL_PREFIX}{}", cask.token));
        item.version = cask.installed.filter(|v| !v.trim().is_empty());
        item.install_date = cask.installed_time.and_then(unix_secs_to_iso_date);
        items.push(item);
    }
    Ok(items)
}

/// Désinstalle un cask (sans `--zap` : les données de l'application restent en place).
pub fn uninstall_cask(token: &str) -> Result<(), String> {
    if !is_valid_brew_name(token) {
        return Err("Nom de paquet Homebrew invalide.".to_string());
    }
    let prefix = find_brew_prefix().ok_or_else(|| "Homebrew est introuvable.".to_string())?;
    let out = run_brew(
        &prefix,
        &["uninstall", "--cask", "--", token],
        UPGRADE_TIMEOUT,
    )?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    eprintln!("[mokuro] brew uninstall {token} : {}", stderr.trim());
    let detail = stderr
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("échec sans explication");
    // Sans terminal, Homebrew ne peut pas demander le mot de passe administrateur.
    Err(format!(
        "Homebrew n'a pas pu désinstaller {token} : {detail}. Si un mot de passe est nécessaire, lancez « brew uninstall --cask {token} » dans le Terminal."
    ))
}

/// Inventaire Homebrew ; vide (sans erreur) quand Homebrew n'est pas installé.
pub fn scan_homebrew() -> Vec<InstalledItem> {
    let Some(prefix) = find_brew_prefix() else {
        return Vec::new();
    };
    match run_brew(&prefix, &["info", "--json=v2", "--installed"], READ_TIMEOUT) {
        Ok(out) if out.status.success() => {
            parse_brew_info(&String::from_utf8_lossy(&out.stdout), &prefix).unwrap_or_else(|e| {
                eprintln!("[mokuro] {e}");
                Vec::new()
            })
        }
        Ok(out) => {
            eprintln!(
                "[mokuro] brew info a échoué : {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
            Vec::new()
        }
        Err(e) => {
            eprintln!("[mokuro] {e}");
            Vec::new()
        }
    }
}

#[derive(Debug, Deserialize)]
struct BrewOutdated {
    #[serde(default)]
    formulae: Vec<BrewOutdatedEntry>,
    #[serde(default)]
    casks: Vec<BrewOutdatedEntry>,
}

#[derive(Debug, Deserialize)]
struct BrewOutdatedEntry {
    name: String,
    #[serde(default)]
    installed_versions: Vec<String>,
    #[serde(default)]
    current_version: String,
    #[serde(default)]
    pinned: bool,
}

/// Convertit `brew outdated --json=v2` en mises à jour, reliées à l'inventaire quand possible.
pub fn parse_brew_outdated(
    raw_json: &str,
    installed: &[InstalledItem],
) -> Result<Vec<PackageUpdate>, String> {
    let outdated: BrewOutdated = serde_json::from_str(raw_json)
        .map_err(|e| format!("Sortie de `brew outdated` illisible : {e}"))?;
    let known: HashMap<&str, &str> = installed
        .iter()
        .map(|item| (item.id.as_str(), item.id.as_str()))
        .collect();

    let entries = outdated
        .formulae
        .into_iter()
        .map(|e| (e, "formula"))
        .chain(outdated.casks.into_iter().map(|e| (e, "cask")));
    let mut updates = Vec::new();
    for (entry, kind) in entries {
        if entry.pinned || !is_valid_brew_name(&entry.name) {
            continue;
        }
        let matched = format!("brew:{kind}:{}", entry.name);
        updates.push(PackageUpdate {
            name: entry.name.clone(),
            package_id: entry.name,
            current_version: entry.installed_versions.last().cloned().unwrap_or_default(),
            available_version: entry.current_version,
            source: if kind == "cask" {
                "homebrew/cask"
            } else {
                "homebrew/core"
            }
            .to_string(),
            matched_item_id: known.get(matched.as_str()).map(|id| (*id).to_string()),
        });
    }
    Ok(updates)
}

fn unavailable_updates_report() -> PackageUpdatesReport {
    PackageUpdatesReport {
        manager: PackageManagerKind::Homebrew,
        manager_available: false,
        updates: Vec::new(),
        skipped_count: 0,
        checked_at_ms: now_ms(),
        index_updated_at_ms: None,
        index_warning: None,
        error: None,
    }
}

/// Date de dernière mise à jour de l'index local Homebrew (cache API JSON ou `FETCH_HEAD` git),
/// en millisecondes depuis l'époque Unix (MOK-135).
fn homebrew_index_updated_at_ms(prefix: &Path, home: Option<&Path>) -> Option<u64> {
    let mut candidates = Vec::new();
    if let Some(h) = home.filter(|h| h.is_absolute()) {
        let api_dir = h
            .join("Library")
            .join("Caches")
            .join("Homebrew")
            .join("api");
        for file in [
            "formula.jws.json",
            "cask.jws.json",
            "formula.json",
            "cask.json",
        ] {
            candidates.push(api_dir.join(file));
        }
    }
    candidates.push(prefix.join("Homebrew").join(".git").join("FETCH_HEAD"));
    candidates.push(
        prefix
            .join("Library")
            .join("Taps")
            .join("homebrew")
            .join("homebrew-core")
            .join(".git")
            .join("FETCH_HEAD"),
    );
    candidates.push(
        prefix
            .join("Library")
            .join("Taps")
            .join("homebrew")
            .join("homebrew-cask")
            .join(".git")
            .join("FETCH_HEAD"),
    );

    candidates
        .into_iter()
        .filter_map(|p| std::fs::metadata(p).ok()?.modified().ok())
        .filter_map(|mtime| {
            mtime
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        })
        .max()
}

fn check_updates_with_runner<F>(
    prefix: &Path,
    home: Option<&Path>,
    installed: &[InstalledItem],
    mut runner: F,
) -> PackageUpdatesReport
where
    F: FnMut(&Path, &[&str], Duration) -> Result<Output, String>,
{
    let index_warning = match runner(prefix, &["update"], READ_TIMEOUT) {
        Ok(out) if out.status.success() => None,
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = stderr
                .lines()
                .chain(stdout.lines())
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.trim().to_string())
                .unwrap_or_else(|| format!("code {:?}", out.status.code()));
            Some(format!(
                "Impossible de rafraîchir l'index Homebrew ({detail}) : résultats basés sur l'index local."
            ))
        }
        Err(err) => Some(format!(
            "Impossible de rafraîchir l'index Homebrew ({err}) : résultats basés sur l'index local."
        )),
    };

    let index_updated_at_ms = homebrew_index_updated_at_ms(prefix, home);
    let checked_at_ms = now_ms();
    let result = runner(prefix, &["outdated", "--json=v2"], READ_TIMEOUT)
        .and_then(|out| parse_brew_outdated(&String::from_utf8_lossy(&out.stdout), installed));

    match result {
        Ok(updates) => PackageUpdatesReport {
            manager: PackageManagerKind::Homebrew,
            manager_available: true,
            updates,
            skipped_count: 0,
            checked_at_ms,
            index_updated_at_ms,
            index_warning,
            error: None,
        },
        Err(err) => PackageUpdatesReport {
            manager: PackageManagerKind::Homebrew,
            manager_available: true,
            updates: Vec::new(),
            skipped_count: 0,
            checked_at_ms,
            index_updated_at_ms,
            index_warning,
            error: Some(err),
        },
    }
}

/// Lignes `brew` et `cask` des paquets installés, avec le nom complet pour les taps tiers.
fn parse_brewfile_entries(raw_json: &str) -> HashMap<String, BrewfileEntry> {
    let Ok(info) = serde_json::from_str::<BrewInfo>(raw_json) else {
        return HashMap::new();
    };
    let entry = |kind, short: String, full: String| {
        let name = if is_valid_brew_name(&full) {
            full
        } else {
            short
        };
        is_valid_brew_name(&name).then_some(BrewfileEntry {
            kind,
            name,
            mas_id: None,
        })
    };
    let formulae = info.formulae.into_iter().filter_map(|f| {
        let id = format!("brew:formula:{}", f.name);
        Some((id, entry("brew", f.name, f.full_name)?))
    });
    let casks = info.casks.into_iter().filter_map(|c| {
        let id = format!("brew:cask:{}", c.token);
        Some((id, entry("cask", c.token, c.full_token)?))
    });
    formulae.chain(casks).collect()
}

/// Identifiant dans l'inventaire de chaque paquet Homebrew. Un cask fusionné avec son `.app` y porte
/// l'identifiant du `.app` : son nom se retrouve dans sa commande de désinstallation.
fn inventory_ids(installed: &[InstalledItem]) -> HashMap<String, String> {
    installed
        .iter()
        .map(|item| {
            let brew_id = item
                .uninstall_string
                .as_deref()
                .filter(|_| item.source == ItemSource::HomebrewCask)
                .and_then(|command| command.strip_prefix(BREW_CASK_UNINSTALL_PREFIX))
                .map_or_else(|| item.id.clone(), |token| format!("brew:cask:{token}"));
            (brew_id, item.id.clone())
        })
        .collect()
}

/// Lignes `mas` des applications du Mac App Store dont l'identifiant est connu.
fn app_store_entries(installed: &[InstalledItem]) -> HashMap<String, BrewfileEntry> {
    installed
        .iter()
        .filter(|item| item.source == ItemSource::MacAppStore)
        .filter_map(|item| {
            let mas_id = app_store_id(Path::new(item.install_location.as_deref()?))?;
            let entry = BrewfileEntry {
                kind: "mas",
                name: item.name.clone(),
                mas_id: Some(mas_id),
            };
            Some((item.id.clone(), entry))
        })
        .collect()
}

fn alnum_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Nom du `.app` d'un élément installé à la main (hors Homebrew, App Store et jeux).
fn manual_app_name(item: &InstalledItem) -> Option<&str> {
    if item.source != ItemSource::MacApp || item.kind == ItemKind::Game {
        return None;
    }
    let name = Path::new(item.install_location.as_deref()?)
        .file_name()?
        .to_str()?;
    name.to_ascii_lowercase().ends_with(".app").then_some(name)
}

/// Casks au nom proche de l'application, du plus proche au plus éloigné. À confirmer ensuite.
fn cask_candidates<'a>(item: &InstalledItem, tokens: &[(String, &'a str)]) -> Vec<&'a str> {
    let Some(app) = manual_app_name(item) else {
        return Vec::new();
    };
    let stem = app.rsplit_once('.').map_or(app, |(stem, _)| stem);
    let keys = [alnum_key(&item.name), alnum_key(stem)];
    let mut found: Vec<(usize, &str)> = tokens
        .iter()
        .filter_map(|(token_key, token)| {
            keys.iter()
                .filter(|key| {
                    key.len() >= 2 && *key == token_key
                        || key.len() >= 4 && token_key.starts_with(key.as_str())
                        || token_key.len() >= 4 && key.starts_with(token_key.as_str())
                })
                .map(|key| (key.len().abs_diff(token_key.len()), *token))
                .min()
        })
        .collect();
    found.sort_unstable();
    found.truncate(MAX_CANDIDATES_PER_APP);
    found.into_iter().map(|(_, token)| token).collect()
}

/// Vrai si une valeur (chaîne ou liste imbriquée) vérifie `test`.
fn any_string(value: &serde_json::Value, test: &dyn Fn(&str) -> bool) -> bool {
    match value {
        serde_json::Value::String(text) => test(text),
        serde_json::Value::Array(values) => values.iter().any(|v| any_string(v, test)),
        _ => false,
    }
}

/// Confirme qu'un cask installe bien cette application : 2 par son identifiant, 1 par le nom exact
/// de son `.app`, 0 sinon.
fn cask_match_level(cask: &BrewCask, item: &InstalledItem) -> u8 {
    let Some(app) = manual_app_name(item) else {
        return 0;
    };
    let bundle_id = item.id.strip_prefix("mac:").unwrap_or_default();
    let is_app = |text: &str| {
        text.rsplit('/')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case(app))
    };
    let mut level = 0;
    for artifact in &cask.artifacts {
        if artifact.get("app").is_some_and(|v| any_string(v, &is_app)) {
            level = level.max(1);
        }
        let steps = artifact.get("uninstall").and_then(|v| v.as_array());
        for step in steps.into_iter().flatten() {
            let quits = step
                .get("quit")
                .is_some_and(|v| any_string(v, &|id| id.eq_ignore_ascii_case(bundle_id)));
            if quits && !bundle_id.is_empty() {
                level = 2;
            }
            if step.get("delete").is_some_and(|v| any_string(v, &is_app)) {
                level = level.max(1);
            }
        }
    }
    level
}

fn pick_suggestions(
    casks: &[BrewCask],
    candidates: &[(&InstalledItem, Vec<&str>)],
) -> HashMap<String, CaskSuggestion> {
    let by_token: HashMap<&str, &BrewCask> = casks
        .iter()
        .filter(|cask| !cask.disabled && is_valid_brew_name(&cask.token))
        .map(|cask| (cask.token.as_str(), cask))
        .collect();
    candidates
        .iter()
        .filter_map(|(item, tokens)| {
            // À égalité : la version stable (sans `@beta`), puis le nom le plus proche.
            let (_, cask) = tokens
                .iter()
                .filter_map(|token| by_token.get(token))
                .map(|cask| (cask_match_level(cask, item), *cask))
                .filter(|(level, _)| *level > 0)
                .min_by_key(|(level, cask)| (u8::MAX - level, cask.token.contains('@')))?;
            let suggestion = CaskSuggestion {
                token: cask.token.clone(),
                homepage: cask
                    .homepage
                    .clone()
                    .filter(|url| url.starts_with("https://") || url.starts_with("http://")),
            };
            Some((item.id.clone(), suggestion))
        })
        .collect()
}

/// Cherche, dans la liste de casks déjà présente sur ce Mac, ceux qui installent les applications
/// posées à la main. Un échec ne bloque pas le pack : il n'y a alors aucune proposition.
fn suggest_casks(prefix: &Path, installed: &[InstalledItem]) -> HashMap<String, CaskSuggestion> {
    let Ok(list) = run_brew(prefix, &["casks"], READ_TIMEOUT) else {
        return HashMap::new();
    };
    let list = String::from_utf8_lossy(&list.stdout);
    let tokens: Vec<(String, &str)> = list
        .lines()
        .map(str::trim)
        .filter(|token| is_valid_brew_name(token) && !token.starts_with("font-"))
        .map(|token| (alnum_key(token), token))
        .collect();
    let candidates: Vec<(&InstalledItem, Vec<&str>)> = installed
        .iter()
        .map(|item| (item, cask_candidates(item, &tokens)))
        .filter(|(_, tokens)| !tokens.is_empty())
        .collect();
    let mut wanted: Vec<&str> = candidates.iter().flat_map(|(_, t)| t.clone()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    wanted.truncate(MAX_CANDIDATES);
    if wanted.is_empty() {
        return HashMap::new();
    }
    let mut args = vec!["info", "--cask", "--json=v2"];
    args.extend(wanted);
    run_brew(prefix, &args, READ_TIMEOUT)
        .ok()
        .and_then(|out| serde_json::from_slice::<BrewInfo>(&out.stdout).ok())
        .map(|info| pick_suggestions(&info.casks, &candidates))
        .unwrap_or_default()
}

/// Homebrew (macOS).
pub struct Homebrew;

impl PackageManager for Homebrew {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Homebrew
    }

    fn is_valid_package_id(&self, id: &str) -> bool {
        is_valid_brew_name(id)
    }

    fn check_updates(&self, installed: &[InstalledItem]) -> PackageUpdatesReport {
        let Some(prefix) = find_brew_prefix() else {
            return unavailable_updates_report();
        };
        let home = std::env::var_os("HOME").map(PathBuf::from);
        check_updates_with_runner(&prefix, home.as_deref(), installed, run_brew)
    }

    fn upgrade(&self, package_id: &str) -> Result<PackageUpgradeResult, String> {
        if !self.is_valid_package_id(package_id) {
            return Err(format!("Identifiant de paquet refusé : {package_id}"));
        }
        let prefix = find_brew_prefix().ok_or_else(|| "Homebrew est introuvable.".to_string())?;
        let out = run_brew_with_options(
            &prefix,
            &["upgrade", "--", package_id],
            UPGRADE_TIMEOUT,
            true,
        )?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        eprintln!(
            "[mokuro] brew upgrade {package_id} (code {:?})\n{}\n{}",
            out.status.code(),
            stdout.trim(),
            stderr.trim()
        );
        if out.status.success() {
            Ok(PackageUpgradeResult {
                package_id: package_id.to_string(),
                success: true,
                message: format!("{package_id} a été mis à jour avec succès."),
                log_path: None,
            })
        } else {
            let detail = stderr
                .lines()
                .chain(stdout.lines())
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Échec de la mise à jour Homebrew.")
                .trim()
                .to_string();
            Ok(PackageUpgradeResult {
                package_id: package_id.to_string(),
                success: false,
                message: detail,
                log_path: None,
            })
        }
    }

    fn discover_installed(&self, installed: &[InstalledItem]) -> PackageDiscoveryReport {
        let checked_at_ms = now_ms();
        let mut hints = BrewfileHints {
            entries: app_store_entries(installed),
            ..Default::default()
        };
        let empty = |hints, available: bool, error: Option<String>| PackageDiscoveryReport {
            manager: PackageManagerKind::Homebrew,
            manager_available: available,
            packages: Vec::new(),
            matched_by_item_id: HashMap::new(),
            brewfile: Some(hints),
            checked_at_ms,
            error,
        };
        let Some(prefix) = find_brew_prefix() else {
            return empty(hints, false, None);
        };
        let read = run_brew(&prefix, &["info", "--json=v2", "--installed"], READ_TIMEOUT).and_then(
            |out| {
                let json = String::from_utf8_lossy(&out.stdout).into_owned();
                parse_brew_info(&json, &prefix).map(|items| (json, items))
            },
        );
        let (json, items) = match read {
            Ok(read) => read,
            Err(err) => return empty(hints, true, Some(err)),
        };
        let inventory_ids = inventory_ids(installed);
        hints.entries.extend(
            parse_brewfile_entries(&json)
                .into_iter()
                .filter_map(|(id, entry)| Some((inventory_ids.get(&id)?.clone(), entry))),
        );
        hints.suggestions = suggest_casks(&prefix, installed);
        let mut matched_by_item_id = HashMap::new();
        let packages = items
            .iter()
            .map(|item| {
                let package = item.id.rsplit(':').next().unwrap_or_default().to_string();
                let matched = inventory_ids.get(&item.id).cloned();
                if let Some(id) = &matched {
                    matched_by_item_id.insert(id.clone(), package.clone());
                }
                DiscoveredPackage {
                    package_identifier: package,
                    source: if item.source == ItemSource::HomebrewCask {
                        "homebrew/cask"
                    } else {
                        "homebrew/core"
                    }
                    .to_string(),
                    matched_item_id: matched,
                }
            })
            .collect();
        PackageDiscoveryReport {
            manager: PackageManagerKind::Homebrew,
            manager_available: true,
            packages,
            matched_by_item_id,
            brewfile: Some(hints),
            checked_at_ms,
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sortie `brew info --json=v2 --installed` abrégée (paquets fictifs).
    const INFO_JSON: &str = r#"{
      "formulae": [
        {"name": "wget", "desc": "Internet file retriever",
         "installed": [{"version": "1.25.0", "time": 1790000000, "installed_on_request": true}]},
        {"name": "libidn2", "desc": "dépendance",
         "installed": [{"version": "2.3.8", "time": 1790000000, "installed_on_request": false}]},
        {"name": "python@3.13",
         "installed": [{"version": "3.13.1", "installed_on_request": true}]},
        {"name": "--evil", "installed": [{"version": "1", "installed_on_request": true}]}
      ],
      "casks": [
        {"token": "nebula-editor", "name": ["Nebula Editor"], "installed": "4.2.0",
         "installed_time": 1795000000,
         "artifacts": [{"uninstall": [{"quit": "io.nebula.editor"}]},
                       {"app": ["Nebula Editor.app"], "target": "/Applications/Nebula Editor.app"}]},
        {"token": "font-tool", "name": [], "installed": "1.0",
         "artifacts": [{"binary": ["/opt/homebrew/share/font-tool/bin/ft"], "target": "/opt/homebrew/bin/ft"}]}
      ]
    }"#;

    /// Sortie `brew outdated --json=v2` abrégée (paquets fictifs).
    const OUTDATED_JSON: &str = r#"{
      "formulae": [
        {"name": "wget", "installed_versions": ["1.24.5"], "current_version": "1.25.0", "pinned": false},
        {"name": "node", "installed_versions": ["22.1.0"], "current_version": "23.0.0", "pinned": true}
      ],
      "casks": [
        {"name": "nebula-editor", "installed_versions": ["4.1.0"], "current_version": "4.2.0"}
      ]
    }"#;

    #[test]
    fn parses_requested_formulae_and_casks_with_their_locations() {
        let items = parse_brew_info(INFO_JSON, Path::new("/opt/homebrew")).unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "brew:formula:wget",
                "brew:formula:python@3.13",
                "brew:cask:nebula-editor",
                "brew:cask:font-tool"
            ]
        );
        let wget = &items[0];
        assert_eq!(wget.source, ItemSource::HomebrewFormula);
        assert_eq!(wget.kind, ItemKind::Program);
        assert_eq!(wget.version.as_deref(), Some("1.25.0"));
        assert_eq!(
            wget.install_location.as_deref(),
            Some("/opt/homebrew/Cellar/wget/1.25.0")
        );
        assert!(wget.install_date.is_some());

        let editor = &items[2];
        assert_eq!(editor.name, "Nebula Editor");
        assert_eq!(editor.source, ItemSource::HomebrewCask);
        assert_eq!(
            editor.install_location.as_deref(),
            Some("/Applications/Nebula Editor.app")
        );
        assert_eq!(editor.drive.as_deref(), Some("/"));

        let tool = &items[3];
        assert_eq!(tool.name, "font-tool");
        assert_eq!(
            tool.install_location.as_deref(),
            Some("/opt/homebrew/Caskroom/font-tool")
        );
        assert!(parse_brew_info("pas du json", Path::new("/opt/homebrew")).is_err());
    }

    #[test]
    fn parses_outdated_packages_skipping_pinned_ones() {
        let installed = parse_brew_info(INFO_JSON, Path::new("/opt/homebrew")).unwrap();
        let updates = parse_brew_outdated(OUTDATED_JSON, &installed).unwrap();
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].package_id, "wget");
        assert_eq!(updates[0].current_version, "1.24.5");
        assert_eq!(updates[0].available_version, "1.25.0");
        assert_eq!(
            updates[0].matched_item_id.as_deref(),
            Some("brew:formula:wget")
        );
        assert_eq!(updates[1].package_id, "nebula-editor");
        assert_eq!(updates[1].source, "homebrew/cask");
        assert_eq!(
            updates[1].matched_item_id.as_deref(),
            Some("brew:cask:nebula-editor")
        );
    }

    #[test]
    fn validates_package_names_with_a_whitelist() {
        for ok in [
            "wget",
            "python@3.13",
            "visual-studio-code",
            "user/tap/tool",
            "c++filt",
            "a",
        ] {
            assert!(is_valid_brew_name(ok), "{ok}");
        }
        for bad in [
            "",
            "-v",
            "--force",
            "wget; rm -rf /",
            "a b",
            "../x",
            "/abs",
            "a/b/c/d",
            " wget",
            "x$(id)",
            "tap/",
        ] {
            assert!(!is_valid_brew_name(bad), "{bad}");
        }
        assert!(Homebrew.upgrade("--greedy").is_err());
    }

    /// Lecture seule sur la vraie installation : `cargo test -- --ignored live_homebrew`.
    #[test]
    #[ignore = "dépend de l'installation Homebrew de la machine"]
    fn live_homebrew_read_only_smoke() {
        if find_brew_prefix().is_none() {
            return;
        }
        let items = scan_homebrew();
        let report = Homebrew.check_updates(&items);
        assert!(report.manager_available);
        assert!(report.error.is_none(), "{:?}", report.error);
        println!(
            "{} éléments, {} mises à jour",
            items.len(),
            report.updates.len()
        );
    }

    #[test]
    fn writes_full_names_for_third_party_taps() {
        let entries = parse_brewfile_entries(
            r#"{"formulae": [{"name": "outil", "full_name": "acme/tap/outil"}, {"name": "wget"}],
                "casks": [{"token": "nebula", "full_token": "nebula"}]}"#,
        );
        assert_eq!(entries["brew:formula:outil"].name, "acme/tap/outil");
        assert_eq!(entries["brew:formula:wget"].name, "wget");
        assert_eq!(entries["brew:cask:nebula"].kind, "cask");
    }

    #[test]
    fn suggests_only_casks_that_install_the_same_app() {
        let app = |id: &str, name: &str, bundle: &str| {
            base_item(
                format!("mac:{id}"),
                name.to_string(),
                ItemSource::MacApp,
                Some(format!("/Applications/{bundle}")),
            )
        };
        let items = [
            app("io.nebula.app", "Nebula", "Nebula.app"),
            app("us.orbit.xos", "orbit.us", "orbit.us.app"),
            app("fr.maison.outil", "Comet", "Comet.app"),
        ];
        let list = ["nebula", "nebula@beta", "nebula-player", "orbit", "comet"];
        let tokens: Vec<(String, &str)> = list.iter().map(|t| (alnum_key(t), *t)).collect();
        let candidates: Vec<_> = items
            .iter()
            .map(|item| (item, cask_candidates(item, &tokens)))
            .collect();
        let info: BrewInfo = serde_json::from_str(
            r#"{"casks": [
              {"token": "nebula@beta", "artifacts": [{"app": ["Nebula.app"]}]},
              {"token": "nebula", "homepage": "https://nebula.example/", "artifacts": [{"app": ["Nebula.app"]}]},
              {"token": "nebula-player", "artifacts": [{"app": ["Nebula Player.app"]}]},
              {"token": "orbit", "homepage": "javascript:alert(1)",
               "artifacts": [{"uninstall": [{"quit": ["us.orbit.xos"]}]}, {"pkg": ["orbit.pkg"]}]},
              {"token": "comet", "artifacts": [{"app": ["Comet Browser.app"]}]}
            ]}"#,
        )
        .expect("casks");
        let found = pick_suggestions(&info.casks, &candidates);
        assert_eq!(found.len(), 2);
        assert_eq!(found["mac:io.nebula.app"].token, "nebula");
        assert_eq!(found["mac:us.orbit.xos"].token, "orbit");
        assert_eq!(found["mac:us.orbit.xos"].homepage, None);
    }

    #[test]
    fn finds_casks_merged_with_their_app() {
        let mut merged = base_item(
            "mac:io.nebula.app".to_string(),
            "Nebula".to_string(),
            ItemSource::HomebrewCask,
            Some("/Applications/Nebula.app".to_string()),
        );
        merged.uninstall_string = Some(format!("{BREW_CASK_UNINSTALL_PREFIX}nebula"));
        let ids = inventory_ids(&[merged]);
        assert_eq!(ids["brew:cask:nebula"], "mac:io.nebula.app");
    }

    #[test]
    fn check_updates_runs_update_before_outdated_and_reads_index_date() {
        use std::os::unix::process::ExitStatusExt;

        let tmp = std::env::temp_dir().join(format!("mokuro-brew-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let api_dir = tmp.join("Library/Caches/Homebrew/api");
        std::fs::create_dir_all(&api_dir).unwrap();
        std::fs::write(api_dir.join("formula.jws.json"), b"{}").unwrap();

        let mut calls: Vec<Vec<String>> = Vec::new();
        let report = check_updates_with_runner(&tmp, Some(&tmp), &[], |_prefix, args, _timeout| {
            calls.push(args.iter().map(|s| (*s).to_string()).collect());
            let stdout = if args.first() == Some(&"outdated") {
                br#"{"formulae":[{"name":"wget","installed_versions":["1.21"],"current_version":"1.25"}],"casks":[]}"#.to_vec()
            } else {
                Vec::new()
            };
            Ok(Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout,
                stderr: Vec::new(),
            })
        });

        let _ = std::fs::remove_dir_all(&tmp);

        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], vec!["update"]);
        assert_eq!(calls[1], vec!["outdated", "--json=v2"]);
        assert!(report.index_warning.is_none());
        assert!(report.index_updated_at_ms.is_some());
        assert_eq!(report.updates.len(), 1);
        assert_eq!(report.updates[0].package_id, "wget");
    }

    #[test]
    fn check_updates_keeps_outdated_and_sets_warning_when_update_fails() {
        use std::os::unix::process::ExitStatusExt;

        let tmp = std::env::temp_dir().join(format!("mokuro-brew-warn-{}", std::process::id()));
        let mut calls: Vec<Vec<String>> = Vec::new();
        let report = check_updates_with_runner(&tmp, Some(&tmp), &[], |_prefix, args, _timeout| {
            calls.push(args.iter().map(|s| (*s).to_string()).collect());
            if args.first() == Some(&"update") {
                Ok(Output {
                    status: std::process::ExitStatus::from_raw(1 << 8),
                    stdout: Vec::new(),
                    stderr: b"Error: Could not resolve host: formulae.brew.sh\n".to_vec(),
                })
            } else {
                Ok(Output {
                    status: std::process::ExitStatus::from_raw(0),
                    stdout: br#"{"formulae":[],"casks":[]}"#.to_vec(),
                    stderr: Vec::new(),
                })
            }
        });

        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], vec!["update"]);
        assert_eq!(calls[1], vec!["outdated", "--json=v2"]);
        assert!(report.error.is_none());
        assert!(
            report
                .index_warning
                .as_deref()
                .is_some_and(|w| w.contains("formulae.brew.sh"))
        );
    }
}
