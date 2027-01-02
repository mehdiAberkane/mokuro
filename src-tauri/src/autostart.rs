//! Lancement automatique de Mokuro au démarrage du système (MOK-87).
//!
//! - Windows : entrée utilisateur `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Mokuro`
//!   (aucun droit administrateur requis), avec lecture de `StartupApproved\Run` pour rester
//!   synchronisé si l'utilisateur la désactive dans le Gestionnaire des tâches.
//! - macOS : LaunchAgent utilisateur `~/Library/LaunchAgents/com.mokuro.app.plist`.

use std::path::Path;

use serde::Serialize;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MACOS_LAUNCH_AGENT_LABEL: &str = "com.mokuro.app";

#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS_STARTUP_APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS_RUN_VALUE: &str = "Mokuro";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartStatus {
    pub enabled: bool,
    pub supported: bool,
    pub scope: String,
    pub note: Option<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
fn quote_windows_run_command(exe_path: &Path, start_minimized: bool) -> String {
    let raw = exe_path.to_string_lossy();
    let trimmed = raw.trim().trim_matches('"');
    if start_minimized {
        format!("\"{trimmed}\" --minimized")
    } else {
        format!("\"{trimmed}\"")
    }
}

/// Dans `StartupApproved\Run`, un premier octet impair (ex. `0x03`, `0x01`) indique que
/// l'utilisateur a désactivé l'entrée depuis le Gestionnaire des tâches Windows.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_startup_approved_disabled(bytes: &[u8]) -> bool {
    matches!(bytes.first(), Some(&first) if first % 2 == 1)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn build_launch_agent_plist(exe_path: &Path, start_minimized: bool) -> String {
    let escaped_path = xml_escape(&exe_path.to_string_lossy());
    let extra_arg = if start_minimized {
        "\n    <string>--minimized</string>"
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{MACOS_LAUNCH_AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{escaped_path}</string>{extra_arg}
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#
    )
}

#[cfg(windows)]
pub fn get_autostart_status() -> Result<AutostartStatus, String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let has_run_entry = hkcu
        .open_subkey(WINDOWS_RUN_KEY)
        .ok()
        .and_then(|key| key.get_value::<String, _>(WINDOWS_RUN_VALUE).ok())
        .is_some_and(|val| !val.trim().is_empty());

    if !has_run_entry {
        return Ok(AutostartStatus {
            enabled: false,
            supported: true,
            scope: "user".to_string(),
            note: None,
        });
    }

    let disabled_by_taskmgr = hkcu
        .open_subkey(WINDOWS_STARTUP_APPROVED_KEY)
        .ok()
        .and_then(|key| key.get_raw_value(WINDOWS_RUN_VALUE).ok())
        .is_some_and(|raw| is_startup_approved_disabled(&raw.bytes));

    Ok(AutostartStatus {
        enabled: !disabled_by_taskmgr,
        supported: true,
        scope: "user".to_string(),
        note: disabled_by_taskmgr.then(|| {
            "L'entrée Mokuro existe mais a été désactivée dans le Gestionnaire des tâches Windows. Réactivez-la ici pour la restaurer.".to_string()
        }),
    })
}

#[cfg(windows)]
pub fn set_autostart_enabled(
    enable: bool,
    start_minimized: bool,
) -> Result<AutostartStatus, String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    if enable {
        let exe = std::env::current_exe()
            .map_err(|err| format!("Impossible de localiser l'exécutable Mokuro : {err}"))?;
        let command = quote_windows_run_command(&exe, start_minimized);
        let (run_key, _) = hkcu.create_subkey(WINDOWS_RUN_KEY).map_err(|err| {
            format!("Impossible d'ouvrir la clé de démarrage utilisateur : {err}")
        })?;
        run_key
            .set_value(WINDOWS_RUN_VALUE, &command)
            .map_err(|err| format!("Impossible d'enregistrer le démarrage automatique : {err}"))?;

        // Si le Gestionnaire des tâches avait marqué l'entrée désactivée, on retire ce blocage.
        if let Ok(approved_key) =
            hkcu.open_subkey_with_flags(WINDOWS_STARTUP_APPROVED_KEY, KEY_SET_VALUE)
        {
            let _ = approved_key.delete_value(WINDOWS_RUN_VALUE);
        }
    } else if let Ok(run_key) = hkcu.open_subkey_with_flags(WINDOWS_RUN_KEY, KEY_SET_VALUE) {
        match run_key.delete_value(WINDOWS_RUN_VALUE) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!(
                    "Impossible de désactiver le démarrage automatique : {err}"
                ));
            }
        }
    }

    get_autostart_status()
}

#[cfg(target_os = "macos")]
fn macos_launch_agent_path() -> Result<std::path::PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "Variable HOME introuvable.".to_string())?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{MACOS_LAUNCH_AGENT_LABEL}.plist")))
}

#[cfg(target_os = "macos")]
pub fn get_autostart_status() -> Result<AutostartStatus, String> {
    let plist_path = macos_launch_agent_path()?;
    Ok(AutostartStatus {
        enabled: plist_path.is_file(),
        supported: true,
        scope: "user".to_string(),
        note: None,
    })
}

#[cfg(target_os = "macos")]
pub fn set_autostart_enabled(
    enable: bool,
    start_minimized: bool,
) -> Result<AutostartStatus, String> {
    let plist_path = macos_launch_agent_path()?;
    if enable {
        let exe = std::env::current_exe()
            .map_err(|err| format!("Impossible de localiser l'exécutable Mokuro : {err}"))?;
        if let Some(parent) = plist_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("Impossible de créer ~/Library/LaunchAgents : {err}"))?;
        }
        let content = build_launch_agent_plist(&exe, start_minimized);
        std::fs::write(&plist_path, content)
            .map_err(|err| format!("Impossible d'écrire le LaunchAgent : {err}"))?;
    } else if let Err(err) = std::fs::remove_file(&plist_path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!("Impossible de supprimer le LaunchAgent : {err}"));
    }

    get_autostart_status()
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn get_autostart_status() -> Result<AutostartStatus, String> {
    Ok(AutostartStatus {
        enabled: false,
        supported: false,
        scope: "user".to_string(),
        note: Some("Non pris en charge sur cette plateforme.".to_string()),
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn set_autostart_enabled(
    _enable: bool,
    _start_minimized: bool,
) -> Result<AutostartStatus, String> {
    Err("Le démarrage automatique n'est pas pris en charge sur cette plateforme.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn quotes_windows_run_command_safely() {
        let path = PathBuf::from(r"C:\Program Files\Mokuro\mokuro.exe");
        assert_eq!(
            quote_windows_run_command(&path, false),
            r#""C:\Program Files\Mokuro\mokuro.exe""#
        );
        assert_eq!(
            quote_windows_run_command(&path, true),
            r#""C:\Program Files\Mokuro\mokuro.exe" --minimized"#
        );
    }

    #[test]
    fn detects_startup_approved_disabled_flag() {
        assert!(!is_startup_approved_disabled(&[]));
        assert!(!is_startup_approved_disabled(&[0x02, 0x00, 0x00, 0x00]));
        assert!(is_startup_approved_disabled(&[0x03, 0x00, 0x00, 0x00]));
    }

    #[test]
    fn builds_valid_macos_launch_agent_plist_with_xml_escaping() {
        let plist = build_launch_agent_plist(
            Path::new("/Applications/Mokuro & Co.app/Contents/MacOS/mokuro"),
            false,
        );
        assert!(plist.contains("<string>com.mokuro.app</string>"));
        assert!(plist.contains("/Applications/Mokuro &amp; Co.app/Contents/MacOS/mokuro"));
        assert!(!plist.contains("--minimized"));
        assert!(plist.contains("<key>RunAtLoad</key>"));

        let minimized_plist = build_launch_agent_plist(
            Path::new("/Applications/Mokuro.app/Contents/MacOS/mokuro"),
            true,
        );
        assert!(minimized_plist.contains("<string>--minimized</string>"));
    }
}
