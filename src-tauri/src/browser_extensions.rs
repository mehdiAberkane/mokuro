//! Inventaire des extensions de navigateurs (MOK-80), en lecture seule.
//!
//! - Chromium : réglages de chaque profil (`Secure Preferences`, `Preferences`) puis
//!   `manifest.json` de l'extension ; Firefox : `extensions.json` ; Safari : `pluginkit`.
//! - Rien n'est modifié : les navigateurs Chromium signent leurs réglages et réparent un dossier
//!   d'extension supprimé de l'extérieur. Mokuro ouvre le navigateur, l'utilisateur y décide.
//! - Le frontend n'envoie qu'un identifiant de navigateur, comparé à une liste fixe.
//! - Le chemin d'une extension chargée à la main n'est jamais suivi : il peut mener n'importe où.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::fs_guard::{MAX_MANIFEST_READ_BYTES, read_bounded, safe_join_relative};

/// Les réglages d'un profil chargé pèsent plusieurs Mo.
const MAX_PROFILE_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_LISTED_HOSTS: usize = 30;
const MAX_TEXT_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionSource {
    /// Boutique officielle du navigateur.
    Store,
    /// Installée depuis un fichier ou un autre site.
    OutsideStore,
    /// Ajoutée par un autre programme de l'ordinateur.
    External,
    /// Imposée par une organisation.
    Policy,
    /// Chargée à la main (mode développeur).
    Unpacked,
    /// Livrée dans une application (Safari).
    App,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserExtension {
    /// Clé unique d'affichage : navigateur, profil et extension.
    pub key: String,
    pub extension_id: String,
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub browser_id: String,
    pub profile_id: String,
    /// `None` : le navigateur ne donne pas l'information.
    pub enabled: Option<bool>,
    pub source: ExtensionSource,
    /// Application qui fournit l'extension (Safari).
    pub provider: Option<String>,
    /// Firefox : extension sans signature valide de Mozilla.
    pub unsigned: bool,
    pub permissions: Vec<String>,
    pub all_sites: bool,
    pub hosts: Vec<String>,
    pub host_count: usize,
    /// Faux si les autorisations n'ont pas pu être lues.
    pub permissions_known: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionBrowser {
    pub id: String,
    pub name: String,
    /// Le système refuse la lecture des données de ce navigateur.
    pub access_denied: bool,
    pub profiles: Vec<BrowserProfile>,
    /// Page interne des extensions, à coller dans la barre d'adresse.
    pub extensions_page: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserExtensionsReport {
    pub browsers: Vec<ExtensionBrowser>,
    pub extensions: Vec<BrowserExtension>,
}

struct BrowserDef {
    id: &'static str,
    name: &'static str,
    page: &'static str,
    /// Dossier des données : sous `%APPDATA%` si `windows_roaming`, sinon `%LOCALAPPDATA%`.
    windows_roaming: bool,
    windows_data: &'static str,
    /// Sous `~/Library/Application Support`.
    mac_data: &'static str,
    windows_exe: &'static str,
    mac_bundle: &'static str,
}

const FIREFOX: &str = "firefox";
const SAFARI: &str = "safari";
const SAFARI_BUNDLE: &str = "com.apple.Safari";

const BROWSERS: [BrowserDef; 5] = [
    BrowserDef {
        id: "chrome",
        name: "Google Chrome",
        page: "chrome://extensions",
        windows_roaming: false,
        windows_data: "Google/Chrome/User Data",
        mac_data: "Google/Chrome",
        windows_exe: "chrome.exe",
        mac_bundle: "com.google.Chrome",
    },
    BrowserDef {
        id: "edge",
        name: "Microsoft Edge",
        page: "edge://extensions",
        windows_roaming: false,
        windows_data: "Microsoft/Edge/User Data",
        mac_data: "Microsoft Edge",
        windows_exe: "msedge.exe",
        mac_bundle: "com.microsoft.edgemac",
    },
    BrowserDef {
        id: "brave",
        name: "Brave",
        page: "brave://extensions",
        windows_roaming: false,
        windows_data: "BraveSoftware/Brave-Browser/User Data",
        mac_data: "BraveSoftware/Brave-Browser",
        windows_exe: "brave.exe",
        mac_bundle: "com.brave.Browser",
    },
    BrowserDef {
        id: "opera",
        name: "Opera",
        page: "opera://extensions",
        windows_roaming: true,
        windows_data: "Opera Software/Opera Stable",
        mac_data: "com.operasoftware.Opera",
        windows_exe: "opera.exe",
        mac_bundle: "com.operasoftware.Opera",
    },
    BrowserDef {
        id: FIREFOX,
        name: "Mozilla Firefox",
        page: "about:addons",
        windows_roaming: true,
        windows_data: "Mozilla/Firefox/Profiles",
        mac_data: "Firefox/Profiles",
        windows_exe: "firefox.exe",
        mac_bundle: "org.mozilla.firefox",
    },
];

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
}

fn data_dir(def: &BrowserDef) -> Option<PathBuf> {
    if cfg!(windows) {
        let base = if def.windows_roaming {
            "APPDATA"
        } else {
            "LOCALAPPDATA"
        };
        Some(env_dir(base)?.join(def.windows_data))
    } else {
        Some(
            env_dir("HOME")?
                .join("Library/Application Support")
                .join(def.mac_data),
        )
    }
}

fn read_json(path: &Path, max_bytes: u64) -> Option<Value> {
    let bytes = read_bounded(path, max_bytes)?;
    // Certains manifestes commencent par une marque d'ordre des octets.
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()
}

/// Texte écrit par l'auteur de l'extension : sans caractère invisible, et de longueur bornée.
fn clean_text(raw: &str) -> Option<String> {
    let text: String = raw
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .take(MAX_TEXT_CHARS)
        .collect();
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    clean_text(value.get(key)?.as_str()?)
}

/// Remplace `__MSG_cle__` par sa traduction, en français de préférence.
fn localized_field(manifest: &Value, key: &str, dir: Option<&Path>) -> Option<String> {
    let raw = manifest.get(key)?.as_str()?;
    let Some(message) = raw
        .strip_prefix("__MSG_")
        .and_then(|rest| rest.strip_suffix("__"))
    else {
        return clean_text(raw);
    };
    let default_locale = manifest
        .get("default_locale")
        .and_then(Value::as_str)
        .unwrap_or("en");
    let locales = dir?.join("_locales");
    ["fr", default_locale, "en"].iter().find_map(|locale| {
        let file = safe_join_relative(&locales, locale)?.join("messages.json");
        let messages = read_json(&file, MAX_MANIFEST_READ_BYTES)?;
        let (_, entry) = messages
            .as_object()?
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(message))?;
        text_field(entry, "message")
    })
}

#[derive(Default)]
struct Access {
    permissions: BTreeSet<String>,
    hosts: BTreeSet<String>,
}

impl Access {
    /// Ajoute une liste d'autorisations ; les anciens manifestes y mêlent les sites.
    fn add(&mut self, list: Option<&Value>) {
        for entry in list.and_then(Value::as_array).into_iter().flatten() {
            match entry {
                Value::String(text) => self.add_one(text),
                // Forme `{"usbDevices": [...]}`.
                Value::Object(map) => map.keys().for_each(|key| self.add_one(key)),
                _ => {}
            }
        }
    }

    fn add_one(&mut self, raw: &str) {
        let Some(text) = clean_text(raw) else {
            return;
        };
        if text == "<all_urls>" || text.contains("://") {
            self.hosts.insert(text);
        } else {
            self.permissions.insert(text);
        }
    }

    fn from_manifest(manifest: &Value) -> Self {
        let mut access = Self::default();
        access.add(manifest.get("permissions"));
        access.add(manifest.get("host_permissions"));
        for script in manifest
            .get("content_scripts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            access.add(script.get("matches"));
        }
        access
    }

    /// Autorisations notées par Chromium dans ses réglages, quand le manifeste est illisible.
    fn from_granted(granted: &Value) -> Self {
        let mut access = Self::default();
        for key in [
            "api",
            "manifest_permissions",
            "explicit_host",
            "scriptable_host",
        ] {
            access.add(granted.get(key));
        }
        access
    }

    fn all_sites(&self) -> bool {
        self.hosts.iter().any(|host| {
            host == "<all_urls>"
                || host
                    .split_once("://")
                    .is_some_and(|(scheme, rest)| scheme != "file" && rest.starts_with("*/"))
        })
    }

    fn apply(self, extension: &mut BrowserExtension) {
        extension.all_sites = self.all_sites();
        extension.host_count = self.hosts.len();
        extension.hosts = self.hosts.into_iter().take(MAX_LISTED_HOSTS).collect();
        extension.permissions = self.permissions.into_iter().collect();
        extension.permissions_known = true;
    }
}

fn blank_extension(browser_id: &str, profile_id: &str, extension_id: &str) -> BrowserExtension {
    BrowserExtension {
        key: format!("{browser_id}:{profile_id}:{extension_id}"),
        extension_id: extension_id.to_string(),
        name: extension_id.to_string(),
        version: None,
        description: None,
        browser_id: browser_id.to_string(),
        profile_id: profile_id.to_string(),
        enabled: None,
        source: ExtensionSource::Unknown,
        provider: None,
        unsigned: false,
        permissions: Vec::new(),
        all_sites: false,
        hosts: Vec::new(),
        host_count: 0,
        permissions_known: false,
    }
}

// ---------------------------------------------------------------------------
// Chromium
// ---------------------------------------------------------------------------

/// Les identifiants Chromium comptent 32 lettres de `a` à `p`.
fn is_chromium_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

fn is_theme_or_app(manifest: &Value) -> bool {
    manifest.get("theme").is_some() || manifest.get("app").is_some()
}

fn from_store(setting: &Value, manifest: &Value) -> bool {
    const STORE_HOSTS: [&str; 4] = [
        "clients2.google.com",
        "edge.microsoft.com",
        "extension-updates.opera.com",
        "extensionupdater.brave.com",
    ];
    if setting.get("from_webstore").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    manifest
        .get("update_url")
        .and_then(Value::as_str)
        .and_then(|url| url.strip_prefix("https://"))
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|host| STORE_HOSTS.contains(&host))
}

fn is_disabled(setting: &Value) -> bool {
    let has_reason = match setting.get("disable_reasons") {
        Some(Value::Array(reasons)) => !reasons.is_empty(),
        Some(reasons) => reasons.as_u64().is_some_and(|mask| mask != 0),
        None => false,
    };
    has_reason || setting.get("state").and_then(Value::as_u64) == Some(0)
}

/// Extension décrite par les réglages d'un profil, `None` si elle n'est pas à montrer.
fn chromium_extension(
    browser_id: &str,
    profile_id: &str,
    extensions_dir: &Path,
    id: &str,
    setting: &Value,
) -> Option<BrowserExtension> {
    // Valeurs de `ManifestLocation` dans Chromium.
    let location = setting.get("location").and_then(Value::as_u64);
    // 5 et 10 : composants du navigateur ; état 2 : extension externe désinstallée.
    if matches!(location, Some(5 | 10)) || setting.get("state").and_then(Value::as_u64) == Some(2) {
        return None;
    }
    let unpacked = matches!(location, Some(4 | 8));
    let dir = setting
        .get("path")
        .and_then(Value::as_str)
        .filter(|_| !unpacked)
        .and_then(|path| safe_join_relative(extensions_dir, path));
    let on_disk = dir
        .as_ref()
        .and_then(|dir| read_json(&dir.join("manifest.json"), MAX_MANIFEST_READ_BYTES));
    let manifest = on_disk.or_else(|| setting.get("manifest").cloned());
    if manifest.is_none() && !unpacked {
        // Trace d'une extension retirée.
        return None;
    }
    if manifest.as_ref().is_some_and(is_theme_or_app) {
        return None;
    }

    let mut extension = blank_extension(browser_id, profile_id, id);
    extension.enabled = Some(!is_disabled(setting));
    let empty = Value::Null;
    let manifest_ref = manifest.as_ref().unwrap_or(&empty);
    extension.source = match location {
        Some(4 | 8) => ExtensionSource::Unpacked,
        Some(7 | 9) => ExtensionSource::Policy,
        Some(2 | 3 | 6) => ExtensionSource::External,
        Some(1) if from_store(setting, manifest_ref) => ExtensionSource::Store,
        Some(1) => ExtensionSource::OutsideStore,
        _ => ExtensionSource::Unknown,
    };
    fill_from_manifest(&mut extension, manifest.as_ref(), dir.as_deref());
    if manifest.is_none()
        && let Some(granted) = setting
            .get("active_permissions")
            .or_else(|| setting.get("granted_permissions"))
    {
        Access::from_granted(granted).apply(&mut extension);
    }
    Some(extension)
}

fn fill_from_manifest(
    extension: &mut BrowserExtension,
    manifest: Option<&Value>,
    dir: Option<&Path>,
) {
    let Some(manifest) = manifest else {
        return;
    };
    if let Some(name) = localized_field(manifest, "name", dir) {
        extension.name = name;
    }
    extension.version = text_field(manifest, "version");
    extension.description = localized_field(manifest, "description", dir);
    Access::from_manifest(manifest).apply(extension);
}

fn version_parts(name: &str) -> Vec<u64> {
    name.split(['.', '_'])
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// Sans réglages lisibles : la version la plus récente de chaque dossier, état inconnu.
fn chromium_from_folders(
    browser_id: &str,
    profile_id: &str,
    extensions_dir: &Path,
) -> Vec<BrowserExtension> {
    let mut found = Vec::new();
    for entry in fs::read_dir(extensions_dir).into_iter().flatten().flatten() {
        let id = entry.file_name().to_string_lossy().to_string();
        if !is_chromium_id(&id) {
            continue;
        }
        let latest = fs::read_dir(entry.path())
            .into_iter()
            .flatten()
            .flatten()
            .max_by_key(|version| version_parts(&version.file_name().to_string_lossy()));
        let Some(dir) = latest.map(|version| version.path()) else {
            continue;
        };
        let Some(manifest) = read_json(&dir.join("manifest.json"), MAX_MANIFEST_READ_BYTES) else {
            continue;
        };
        if is_theme_or_app(&manifest) {
            continue;
        }
        let mut extension = blank_extension(browser_id, profile_id, &id);
        fill_from_manifest(&mut extension, Some(&manifest), Some(&dir));
        found.push(extension);
    }
    found
}

fn scan_chromium_profile(
    browser_id: &str,
    profile_id: &str,
    profile: &Path,
) -> Vec<BrowserExtension> {
    let extensions_dir = profile.join("Extensions");
    let mut settings: Map<String, Value> = Map::new();
    // `Secure Preferences` d'abord : c'est là que Windows et macOS rangent les extensions.
    for file in ["Secure Preferences", "Preferences"] {
        let Some(mut prefs) = read_json(&profile.join(file), MAX_PROFILE_FILE_BYTES) else {
            continue;
        };
        if let Some(Value::Object(entries)) = prefs.pointer_mut("/extensions/settings") {
            for (id, setting) in std::mem::take(entries) {
                if is_chromium_id(&id) {
                    settings.entry(id).or_insert(setting);
                }
            }
        }
    }
    if settings.is_empty() {
        return chromium_from_folders(browser_id, profile_id, &extensions_dir);
    }
    settings
        .iter()
        .filter_map(|(id, setting)| {
            chromium_extension(browser_id, profile_id, &extensions_dir, id, setting)
        })
        .collect()
}

fn scan_chromium(def: &BrowserDef, root: &Path) -> (Vec<BrowserProfile>, Vec<BrowserExtension>) {
    let local_state = read_json(&root.join("Local State"), MAX_PROFILE_FILE_BYTES);
    let mut profiles = Vec::new();
    let mut extensions = Vec::new();
    for path in crate::browser_clean::discover_chromium_profiles(root) {
        let id = if path == root {
            "Default".to_string()
        } else {
            path.file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        let name = local_state
            .as_ref()
            .and_then(|state| state.get("profile")?.get("info_cache")?.get(&id))
            .and_then(|info| text_field(info, "name"))
            .unwrap_or_else(|| id.clone());
        extensions.extend(scan_chromium_profile(def.id, &id, &path));
        profiles.push(BrowserProfile { id, name });
    }
    (profiles, extensions)
}

// ---------------------------------------------------------------------------
// Firefox
// ---------------------------------------------------------------------------

fn firefox_locale_text(addon: &Value, key: &str) -> Option<String> {
    let french = addon
        .get("locales")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|locale| {
            locale
                .get("locales")
                .and_then(Value::as_array)
                .is_some_and(|names| names.iter().any(|name| name.as_str() == Some("fr")))
        })
        .and_then(|locale| text_field(locale, key));
    french.or_else(|| text_field(addon.get("defaultLocale")?, key))
}

fn firefox_extension(profile_id: &str, addon: &Value) -> Option<BrowserExtension> {
    let location = addon.get("location").and_then(Value::as_str).unwrap_or("");
    // Modules livrés avec Firefox.
    if addon.get("type").and_then(Value::as_str) != Some("extension")
        || addon.get("hidden").and_then(Value::as_bool) == Some(true)
        || location.starts_with("app-builtin")
        || location.starts_with("app-system")
    {
        return None;
    }
    let id = text_field(addon, "id")?;
    let mut extension = blank_extension(FIREFOX, profile_id, &id);
    if let Some(name) = firefox_locale_text(addon, "name") {
        extension.name = name;
    }
    extension.version = text_field(addon, "version");
    extension.description = firefox_locale_text(addon, "description");
    extension.enabled = addon.get("active").and_then(Value::as_bool);
    // `AddonManager.SIGNEDSTATE_*` : 0 ou moins, signature absente ou invalide.
    extension.unsigned = addon
        .get("signedState")
        .and_then(Value::as_i64)
        .is_some_and(|state| state <= 0);

    let installed_by = addon
        .pointer("/installTelemetryInfo/source")
        .and_then(Value::as_str);
    let from_mozilla = addon
        .get("sourceURI")
        .and_then(Value::as_str)
        .is_some_and(|url| url.starts_with("https://addons.mozilla.org/"));
    extension.source = if location == "app-temporary" {
        ExtensionSource::Unpacked
    } else if installed_by == Some("enterprise-policy") {
        ExtensionSource::Policy
    } else if addon.get("foreignInstall").and_then(Value::as_bool) == Some(true) {
        ExtensionSource::External
    } else if from_mozilla || matches!(installed_by, Some("amo" | "disco")) {
        ExtensionSource::Store
    } else if matches!(installed_by, Some("file-url" | "about:addons")) {
        ExtensionSource::OutsideStore
    } else {
        ExtensionSource::Unknown
    };

    if let Some(granted) = addon.get("userPermissions").filter(|v| v.is_object()) {
        let mut access = Access::default();
        access.add(granted.get("permissions"));
        access.add(granted.get("origins"));
        access.apply(&mut extension);
    }
    Some(extension)
}

fn scan_firefox(root: &Path) -> (Vec<BrowserProfile>, Vec<BrowserExtension>) {
    let mut profiles = Vec::new();
    let mut extensions = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let file = entry.path().join("extensions.json");
        // Un profil jamais ouvert n'a pas ce fichier.
        let Some(data) = read_json(&file, MAX_PROFILE_FILE_BYTES) else {
            continue;
        };
        let id = entry.file_name().to_string_lossy().to_string();
        // Dossier `a1b2c3d4.nom`.
        let name = id
            .split_once('.')
            .map_or(id.as_str(), |(_, name)| name)
            .to_string();
        extensions.extend(
            data.get("addons")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|addon| firefox_extension(&id, addon)),
        );
        profiles.push(BrowserProfile { id, name });
    }
    profiles.sort_by(|a, b| a.id.cmp(&b.id));
    (profiles, extensions)
}

// ---------------------------------------------------------------------------
// Safari
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod safari {
    use super::*;

    const PROFILE: &str = "Safari";
    const KINDS: [&str; 3] = [
        "com.apple.Safari.web-extension",
        "com.apple.Safari.extension",
        "com.apple.Safari.content-blocker",
    ];

    #[derive(Debug, Default, PartialEq, Eq)]
    pub(super) struct Plugin {
        pub(super) id: String,
        pub(super) version: String,
        pub(super) path: Option<PathBuf>,
        pub(super) name: Option<String>,
        pub(super) parent: Option<String>,
    }

    /// Sortie de `pluginkit -mvv` : `id(version)` puis des lignes `Clé = valeur`.
    pub(super) fn parse(output: &str) -> Vec<Plugin> {
        let mut plugins: Vec<Plugin> = Vec::new();
        for line in output.lines() {
            if let Some((key, value)) = line.split_once(" = ") {
                let Some(plugin) = plugins.last_mut() else {
                    continue;
                };
                match key.trim() {
                    "Path" => {
                        plugin.path = Some(PathBuf::from(value.trim())).filter(|path| {
                            path.is_absolute() && path.extension().is_some_and(|e| e == "appex")
                        });
                    }
                    "Display Name" => plugin.name = clean_text(value),
                    "Parent Name" => plugin.parent = clean_text(value),
                    _ => {}
                }
                continue;
            }
            // Un signe de préférence (`+`, `-`, `!`…) peut précéder l'identifiant.
            let header = line.trim_start_matches(|c: char| !c.is_alphanumeric());
            if let Some((id, version)) = header
                .trim_end()
                .strip_suffix(')')
                .and_then(|h| h.rsplit_once('('))
                && !id.contains(char::is_whitespace)
            {
                plugins.push(Plugin {
                    id: id.to_string(),
                    version: version.to_string(),
                    ..Plugin::default()
                });
            }
        }
        plugins
    }

    /// Accès aux sites déclaré par une extension d'application (`SFSafariWebsiteAccess`).
    fn website_access(contents: &Path) -> Option<Access> {
        let bytes = read_bounded(&contents.join("Info.plist"), MAX_MANIFEST_READ_BYTES)?;
        let info: plist::Value = plist::from_bytes(&bytes).ok()?;
        let access = info
            .as_dictionary()?
            .get("NSExtension")?
            .as_dictionary()?
            .get("SFSafariWebsiteAccess")?
            .as_dictionary()?;
        let mut result = Access::default();
        match access.get("Level")?.as_string()? {
            "All" => result.add_one("<all_urls>"),
            "Some" => {
                for domain in access.get("Allowed Domains")?.as_array()? {
                    if let Some(domain) = domain.as_string() {
                        result.add_one(&format!("*://{domain}/*"));
                    }
                }
            }
            _ => {}
        }
        Some(result)
    }

    fn to_extension(kind: &str, plugin: Plugin) -> BrowserExtension {
        let mut extension = blank_extension(SAFARI, PROFILE, &plugin.id);
        extension.source = ExtensionSource::App;
        if let Some(contents) = plugin.path.map(|path| path.join("Contents")) {
            if kind == KINDS[0] {
                let dir = contents.join("Resources");
                let manifest = read_json(&dir.join("manifest.json"), MAX_MANIFEST_READ_BYTES);
                fill_from_manifest(&mut extension, manifest.as_ref(), Some(&dir));
            } else if kind == KINDS[1] {
                if let Some(access) = website_access(&contents) {
                    access.apply(&mut extension);
                }
            } else {
                // Un bloqueur de contenu fournit des règles et ne lit aucune page.
                Access::default().apply(&mut extension);
            }
        }
        if let Some(name) = plugin.name.or_else(|| plugin.parent.clone()) {
            extension.name = name;
        }
        extension.version = clean_text(&plugin.version);
        extension.provider = plugin.parent;
        extension
    }

    pub(super) fn scan() -> (ExtensionBrowser, Vec<BrowserExtension>) {
        let extensions = KINDS
            .iter()
            .flat_map(|kind| {
                let output = Command::new("/usr/bin/pluginkit")
                    .args(["-mvv", "-p", kind])
                    .output();
                let text = output
                    .map(|out| String::from_utf8_lossy(&out.stdout).to_string())
                    .unwrap_or_default();
                parse(&text)
                    .into_iter()
                    .map(|plugin| to_extension(kind, plugin))
                    .collect::<Vec<_>>()
            })
            .collect();
        let browser = ExtensionBrowser {
            id: SAFARI.to_string(),
            name: "Safari".to_string(),
            access_denied: false,
            profiles: vec![BrowserProfile {
                id: PROFILE.to_string(),
                name: PROFILE.to_string(),
            }],
            extensions_page: None,
        };
        (browser, extensions)
    }
}

// ---------------------------------------------------------------------------
// API
// ---------------------------------------------------------------------------

fn scan_browser(
    def: &BrowserDef,
    root: &Path,
) -> Option<(ExtensionBrowser, Vec<BrowserExtension>)> {
    let access_denied = match fs::read_dir(root) {
        Ok(_) => false,
        // Dit à l'utilisateur plutôt que de laisser croire que le navigateur est absent.
        Err(err) if err.kind() == ErrorKind::PermissionDenied => true,
        Err(_) => return None,
    };
    let (profiles, extensions) = if access_denied {
        (Vec::new(), Vec::new())
    } else if def.id == FIREFOX {
        scan_firefox(root)
    } else {
        scan_chromium(def, root)
    };
    if profiles.is_empty() && !access_denied {
        return None;
    }
    let browser = ExtensionBrowser {
        id: def.id.to_string(),
        name: def.name.to_string(),
        access_denied,
        profiles,
        extensions_page: Some(def.page.to_string()),
    };
    Some((browser, extensions))
}

pub fn list_browser_extensions() -> BrowserExtensionsReport {
    let mut report = BrowserExtensionsReport {
        browsers: Vec::new(),
        extensions: Vec::new(),
    };
    let found = BROWSERS
        .iter()
        .filter_map(|def| scan_browser(def, &data_dir(def)?));
    #[cfg(target_os = "macos")]
    let found = found.chain(std::iter::once_with(safari::scan));
    for (browser, extensions) in found {
        report.browsers.push(browser);
        report.extensions.extend(extensions);
    }
    let order: HashMap<&str, usize> = report
        .browsers
        .iter()
        .enumerate()
        .map(|(index, browser)| (browser.id.as_str(), index))
        .collect();
    report.extensions.sort_by_cached_key(|extension| {
        (
            order.get(extension.browser_id.as_str()).copied(),
            extension.name.to_lowercase(),
            extension.profile_id.clone(),
        )
    });
    report
}

/// Chemin du navigateur déclaré dans `App Paths` par son installeur.
#[cfg(windows)]
fn browser_executable(exe: &str) -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .find_map(|hive| {
            let raw: String = RegKey::predef(hive)
                .open_subkey(format!(
                    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{exe}"
                ))
                .ok()?
                .get_value("")
                .ok()?;
            let path = crate::fs_guard::trusted_local_path(&raw)?;
            let same_name = path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(exe));
            (same_name && path.is_file()).then_some(path)
        })
}

/// Ouvre un navigateur de la liste fixe. Aucune adresse ne lui est passée : Chromium refuse
/// ses pages internes sur la ligne de commande.
pub fn open_browser(browser_id: &str) -> Result<(), String> {
    let known = BROWSERS
        .iter()
        .map(|def| (def.id, def.windows_exe, def.mac_bundle))
        .chain([(SAFARI, "", SAFARI_BUNDLE)])
        .find(|(id, _, _)| *id == browser_id);
    let Some((_, _exe, _bundle)) = known else {
        return Err("Navigateur inconnu.".to_string());
    };

    #[cfg(windows)]
    {
        let path = browser_executable(_exe)
            .ok_or_else(|| "Ce navigateur est introuvable sur ce PC.".to_string())?;
        Command::new(path)
            .spawn()
            .map(drop)
            .map_err(|err| format!("Impossible d'ouvrir le navigateur : {err}"))
    }

    #[cfg(not(windows))]
    {
        let status = Command::new("/usr/bin/open")
            .args(["-b", _bundle])
            .status()
            .map_err(|err| format!("Impossible d'ouvrir le navigateur : {err}"))?;
        if status.success() {
            Ok(())
        } else {
            Err("Ce navigateur est introuvable sur ce Mac.".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const STORE_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const LOCAL_ID: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const COMPONENT_ID: &str = "cccccccccccccccccccccccccccccccc";
    const GHOST_ID: &str = "dddddddddddddddddddddddddddddddd";

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("mokuro_ext_{name}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("dossier temporaire");
            Self(dir)
        }

        fn write(&self, rel: &str, value: &Value) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("dossier");
            fs::write(path, value.to_string()).expect("fichier");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn store_manifest() -> Value {
        json!({
            "name": "__MSG_appName__",
            "version": "2.1",
            "default_locale": "en",
            "update_url": "https://clients2.google.com/service/update2/crx",
            "permissions": ["tabs", "cookies", {"usbDevices": []}],
            "host_permissions": ["https://*.example.com/*"],
            "content_scripts": [{"matches": ["*://*/*"]}]
        })
    }

    #[test]
    fn chromium_profiles_are_read_from_settings_and_manifests() {
        let tmp = TempDir::new("chromium");
        tmp.write(
            "Local State",
            &json!({"profile": {"info_cache": {"Default": {"name": "Travail"}}}}),
        );
        let base = format!("Default/Extensions/{STORE_ID}/2.1_0");
        tmp.write(&format!("{base}/manifest.json"), &store_manifest());
        tmp.write(
            &format!("{base}/_locales/fr/messages.json"),
            &json!({"appname": {"message": "Bloqueur\u{202E} fictif"}}),
        );
        tmp.write(
            "Default/Secure Preferences",
            &json!({"extensions": {"settings": {
                STORE_ID: {"location": 1, "path": format!("{STORE_ID}/2.1_0"), "disable_reasons": [1]},
                LOCAL_ID: {"location": 4, "path": "/ailleurs/projet",
                    "active_permissions": {"api": ["debugger"], "explicit_host": ["<all_urls>"]}},
                COMPONENT_ID: {"location": 5, "manifest": {"name": "Interne"}},
                GHOST_ID: {"location": 1, "path": format!("{GHOST_ID}/1_0")},
                "../../evil": {"location": 1, "manifest": {"name": "Faux"}}
            }}}),
        );

        let (browser, extensions) = scan_browser(&BROWSERS[0], &tmp.0).expect("navigateur");
        assert_eq!(browser.profiles[0].name, "Travail");
        assert_eq!(extensions.len(), 2);

        let store = extensions
            .iter()
            .find(|e| e.extension_id == STORE_ID)
            .unwrap();
        assert_eq!(store.name, "Bloqueur fictif");
        assert_eq!(store.enabled, Some(false));
        assert_eq!(store.source, ExtensionSource::Store);
        assert_eq!(store.permissions, ["cookies", "tabs", "usbDevices"]);
        assert!(store.all_sites);
        assert_eq!(store.host_count, 2);

        let local = extensions
            .iter()
            .find(|e| e.extension_id == LOCAL_ID)
            .unwrap();
        assert_eq!(local.source, ExtensionSource::Unpacked);
        assert_eq!(local.enabled, Some(true));
        assert_eq!(local.permissions, ["debugger"]);
        assert!(local.all_sites);
    }

    #[test]
    fn a_path_outside_the_extensions_folder_is_not_read() {
        let tmp = TempDir::new("escape");
        tmp.write("secret/manifest.json", &json!({"name": "Hors dossier"}));
        let found = chromium_extension(
            "chrome",
            "Default",
            &tmp.0.join("Extensions"),
            STORE_ID,
            &json!({"location": 1, "path": "../secret"}),
        );
        assert!(found.is_none());
    }

    #[test]
    fn folders_are_used_when_settings_are_missing() {
        let tmp = TempDir::new("folders");
        for version in ["9.0_0", "10.0_0"] {
            tmp.write(
                &format!("Extensions/{STORE_ID}/{version}/manifest.json"),
                &json!({"name": "Exemple", "version": version}),
            );
        }
        let found = scan_chromium_profile("chrome", "Default", &tmp.0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].version.as_deref(), Some("10.0_0"));
        assert_eq!(found[0].enabled, None);
    }

    #[test]
    fn disabled_state_supports_old_and_new_formats() {
        assert!(is_disabled(&json!({"state": 0})));
        assert!(is_disabled(&json!({"disable_reasons": 1})));
        assert!(is_disabled(&json!({"disable_reasons": [8192]})));
        assert!(!is_disabled(&json!({"state": 1, "disable_reasons": 0})));
        assert!(!is_disabled(&json!({"disable_reasons": []})));
    }

    #[test]
    fn only_wildcard_hosts_count_as_all_sites() {
        let all = |host: &str| {
            let mut access = Access::default();
            access.add_one(host);
            access.all_sites()
        };
        for host in ["<all_urls>", "*://*/*", "https://*/*"] {
            assert!(all(host), "{host}");
        }
        for host in ["https://*.example.com/*", "file:///*", "tabs"] {
            assert!(!all(host), "{host}");
        }
    }

    #[test]
    fn firefox_lists_user_extensions_only() {
        let tmp = TempDir::new("firefox");
        tmp.write(
            "ab12.default-release/extensions.json",
            &json!({"addons": [
                {"id": "a@example.org", "type": "extension", "location": "app-profile", "version": "1.2",
                 "active": true, "signedState": 2, "defaultLocale": {"name": "Sample"},
                 "locales": [{"locales": ["fr"], "name": "Exemple"}],
                 "sourceURI": "https://addons.mozilla.org/x.xpi",
                 "userPermissions": {"permissions": ["history"], "origins": ["<all_urls>"]}},
                {"id": "b@example.org", "type": "extension", "location": "app-profile", "active": false,
                 "signedState": 0, "foreignInstall": true, "defaultLocale": {"name": "Ajoutée"}},
                {"id": "c@mozilla.org", "type": "extension", "location": "app-builtin"},
                {"id": "d@example.org", "type": "theme", "location": "app-profile"}
            ]}),
        );
        fs::create_dir_all(tmp.0.join("cd34.default")).expect("profil vide");

        let (profiles, extensions) = scan_firefox(&tmp.0);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "default-release");
        assert_eq!(extensions.len(), 2);
        assert_eq!(extensions[0].name, "Exemple");
        assert_eq!(extensions[0].source, ExtensionSource::Store);
        assert!(extensions[0].all_sites && !extensions[0].unsigned);
        assert_eq!(extensions[1].source, ExtensionSource::External);
        assert!(extensions[1].unsigned && !extensions[1].permissions_known);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_browser_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new("denied");
        let root = tmp.0.join("data");
        fs::create_dir(&root).expect("dossier");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o000)).expect("droits");
        let result = scan_browser(&BROWSERS[0], &root);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("droits");
        assert!(result.expect("signalé").0.access_denied);
        assert!(scan_browser(&BROWSERS[0], &tmp.0.join("absent")).is_none());
    }

    #[test]
    fn open_browser_rejects_unknown_ids() {
        for id in ["", "Chrome", "com.apple.Terminal", "../chrome"] {
            assert!(open_browser(id).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pluginkit_output_is_parsed() {
        let output = "+    org.example.Blocker.ext(1.4)\n\
            \t            Path = /Applications/Blocker.app/Contents/PlugIns/ext.appex\n\
            \t    Display Name = Blocker (Safari)\n\
            \t     Parent Name = Blocker\n\n\
            \x20    org.example.Other(2.0)\n\
            \t            Path = relatif/ext.appex\n (2 plug-ins)\n";
        let plugins = safari::parse(output);
        assert_eq!(plugins.len(), 2);
        assert_eq!(plugins[0].id, "org.example.Blocker.ext");
        assert_eq!(plugins[0].version, "1.4");
        assert_eq!(plugins[0].name.as_deref(), Some("Blocker (Safari)"));
        assert_eq!(plugins[0].parent.as_deref(), Some("Blocker"));
        assert_eq!(plugins[1].id, "org.example.Other");
        assert!(plugins[1].path.is_none());
    }
}
