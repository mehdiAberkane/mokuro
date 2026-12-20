//! Anonymisation des chemins contenant le profil utilisateur Windows (Audit SEC-02) :
//! remplace dynamiquement le profil local par `%LOCALAPPDATA%`, `%APPDATA%` ou `%USERPROFILE%`
//! à l'affichage comme à l'export afin d'éviter toute fuite de PII.

use std::env;

use crate::models::{InstalledItem, InventorySnapshot};

/// Normalise une chaîne pour la comparaison de chemins (minuscules ASCII et `/` -> `\`).
fn fold_path_ascii(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            if c == '/' {
                '\\'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

/// Remplace toutes les occurrences (insensible à la casse et au sens des barres `\`/`/`)
/// d'un préfixe dans une chaîne.
fn replace_ascii_case_insensitive(input: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return input.to_string();
    }

    let input_folded = fold_path_ascii(input);
    let needle_folded = fold_path_ascii(needle);

    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_pos) = input_folded[cursor..].find(&needle_folded) {
        let abs_pos = cursor + rel_pos;
        let end_pos = abs_pos + needle_folded.len();

        // Vérifier que la fin de la correspondance tombe sur un séparateur, guillemet, espace ou fin de chaîne
        let boundary_ok = matches!(
            input[end_pos..].chars().next(),
            None | Some('\\')
                | Some('/')
                | Some('"')
                | Some('\'')
                | Some(' ')
                | Some(',')
                | Some(')')
                | Some('\n')
                | Some('\r')
        );

        if boundary_ok {
            out.push_str(&input[cursor..abs_pos]);
            out.push_str(replacement);
            cursor = end_pos;
        } else {
            let next_char_len = input[abs_pos..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&input[cursor..abs_pos + next_char_len]);
            cursor = abs_pos + next_char_len;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

/// Remplace un nom de compte isolé (insensible à la casse ASCII) sur des frontières de mot/chemin.
fn replace_account_name_isolated(input: &str, account: &str, replacement: &str) -> String {
    let trimmed = account.trim();
    if trimmed.len() < 3
        || trimmed.eq_ignore_ascii_case("public")
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("users")
        || trimmed.eq_ignore_ascii_case("user")
    {
        return input.to_string();
    }

    let input_lower = input.to_ascii_lowercase();
    let needle_lower = trimmed.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    let is_word_char = |c: char| c.is_alphanumeric() || c == '_';

    while let Some(rel_pos) = input_lower[cursor..].find(&needle_lower) {
        let abs_pos = cursor + rel_pos;
        let end_pos = abs_pos + needle_lower.len();
        let before_ok = input[..abs_pos]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c));
        let after_ok = input[end_pos..]
            .chars()
            .next()
            .is_none_or(|c| !is_word_char(c));

        if before_ok && after_ok {
            out.push_str(&input[cursor..abs_pos]);
            out.push_str(replacement);
            cursor = end_pos;
        } else {
            let step = input[abs_pos..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&input[cursor..abs_pos + step]);
            cursor = abs_pos + step;
        }
    }

    out.push_str(&input[cursor..]);
    out
}

/// Anonymise tout motif générique `<X>:\Users\<NomUtilisateur>` ou `<X>:/Users/<NomUtilisateur>`
/// (y compris les noms de compte contenant des espaces, ex. `Jean Dupont`) restant dans un texte.
fn anonymize_generic_windows_users(input: &str) -> String {
    let mut current = input.to_string();
    let mut search_from = 0;

    while search_from < current.len() {
        let folded = fold_path_ascii(&current);
        let Some(rel) = folded[search_from..].find(":\\users\\") else {
            break;
        };
        let colon_pos = search_from + rel;
        if colon_pos == 0 {
            search_from = colon_pos + 8;
            continue;
        }

        let drive_pos = colon_pos - 1;
        if !current.as_bytes()[drive_pos].is_ascii_alphabetic() {
            search_from = colon_pos + 8;
            continue;
        }

        let user_start = colon_pos + ":\\users\\".len();
        let tail = &current[user_start..];
        // S'arrêter au prochain séparateur de chemin (`\` ou `/`) ou délimiteur fort (`"`, `'`, `,`, saut de ligne).
        // Les espaces sont autorisés dans un nom d'utilisateur Windows (ex. `Jean Dupont`), sauf s'ils
        // précèdent un argument de ligne de commande sans séparateur de chemin ensuite.
        let user_len = tail
            .find(['\\', '/', '"', '\'', ',', '\n', '\r'])
            .unwrap_or(tail.len());
        if user_len == 0 {
            search_from = user_start;
            continue;
        }

        let user_end = user_start + user_len;
        let user_name = current[user_start..user_end].trim_end();
        // Ne pas masquer les dossiers systèmes partagés Windows (`Public`, `Default`)
        if user_name.is_empty()
            || user_name.eq_ignore_ascii_case("public")
            || user_name.eq_ignore_ascii_case("default")
        {
            search_from = user_end;
            continue;
        }

        let rest_folded = fold_path_ascii(&current[user_end..]);
        let (replace_end, token) = if rest_folded.starts_with("\\appdata\\local\\")
            || rest_folded == "\\appdata\\local"
            || rest_folded.starts_with("\\appdata\\local\"")
            || rest_folded.starts_with("\\appdata\\local ")
        {
            (user_end + "\\appdata\\local".len(), "%LOCALAPPDATA%")
        } else if rest_folded.starts_with("\\appdata\\roaming\\")
            || rest_folded == "\\appdata\\roaming"
            || rest_folded.starts_with("\\appdata\\roaming\"")
            || rest_folded.starts_with("\\appdata\\roaming ")
        {
            (user_end + "\\appdata\\roaming".len(), "%APPDATA%")
        } else {
            (user_end, "%USERPROFILE%")
        };

        let mut next = String::with_capacity(current.len());
        next.push_str(&current[..drive_pos]);
        next.push_str(token);
        next.push_str(&current[replace_end..]);
        search_from = drive_pos + token.len();
        current = next;
    }

    current
}

/// Anonymise tout motif `/Users/<nom>` (profil macOS) en `~`, hors dossier partagé `Shared`.
/// Le motif n'est reconnu qu'en début de chemin : précédé d'un début de texte, d'un espace,
/// d'un guillemet, d'un `=` ou d'une virgule (jamais au milieu d'un autre chemin).
fn anonymize_generic_posix_users(input: &str) -> String {
    const NEEDLE: &str = "/Users/";
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = input[cursor..].find(NEEDLE) {
        let start = cursor + rel;
        let preceded_ok = input[..start]
            .chars()
            .next_back()
            .is_none_or(|c| matches!(c, ' ' | '"' | '\'' | '=' | ',' | '(' | '\t' | '\n'));
        let name_start = start + NEEDLE.len();
        let name_len = input[name_start..]
            .find(['/', '"', '\'', ' ', ',', ')', '\t', '\n'])
            .unwrap_or(input.len() - name_start);
        let name = &input[name_start..name_start + name_len];
        if !preceded_ok || name.is_empty() || name.eq_ignore_ascii_case("shared") {
            out.push_str(&input[cursor..name_start]);
            cursor = name_start;
            continue;
        }
        out.push_str(&input[cursor..start]);
        out.push('~');
        cursor = name_start + name_len;
    }
    out.push_str(&input[cursor..]);
    out
}

/// Anonymise une chaîne de chemin ou de commande avec des racines injectées (testable).
pub fn anonymize_text_with_roots(
    input: &str,
    local_app_data: Option<&str>,
    roaming_app_data: Option<&str>,
    user_profile: Option<&str>,
) -> String {
    let mut out = input.to_string();

    if let Some(local) = local_app_data.map(|s| s.trim_end_matches(['\\', '/'])) {
        out = replace_ascii_case_insensitive(&out, local, "%LOCALAPPDATA%");
    }
    if let Some(roaming) = roaming_app_data.map(|s| s.trim_end_matches(['\\', '/'])) {
        out = replace_ascii_case_insensitive(&out, roaming, "%APPDATA%");
    }
    if let Some(profile) = user_profile.map(|s| s.trim_end_matches(['\\', '/'])) {
        out = replace_ascii_case_insensitive(&out, profile, "%USERPROFILE%");
    }

    out = anonymize_generic_posix_users(&anonymize_generic_windows_users(&out));

    // Remplacer le nom du compte lui-même s'il apparaît encore en clair dans le texte
    if let Some(account) = user_profile
        .map(|s| s.trim_end_matches(['\\', '/']))
        .and_then(|p| p.rsplit(['\\', '/']).next())
    {
        out = replace_account_name_isolated(&out, account, "%USERNAME%");
    }

    out
}

/// Anonymise une chaîne en s'appuyant sur les variables d'environnement de la session courante.
pub fn anonymize_text(input: &str) -> String {
    let local = env::var("LOCALAPPDATA").ok();
    let roaming = env::var("APPDATA").ok();
    let profile = env::var("USERPROFILE").ok();
    // Hors Windows, le dossier personnel (`HOME`, même hors de /Users) devient `~`.
    let home = env::var("HOME")
        .ok()
        .filter(|home| cfg!(not(windows)) && home.trim_end_matches('/').len() > 1);
    let input = match home {
        Some(home) => replace_ascii_case_insensitive(input, home.trim_end_matches('/'), "~"),
        None => input.to_string(),
    };
    anonymize_text_with_roots(
        &input,
        local.as_deref(),
        roaming.as_deref(),
        profile.as_deref(),
    )
}

/// Retourne une copie anonymisée d'un `InstalledItem` (aucun nom d'utilisateur local exposé).
pub fn anonymize_item(item: &InstalledItem) -> InstalledItem {
    let mut cloned = item.clone();
    cloned.id = anonymize_text(&cloned.id);
    cloned.install_location = cloned.install_location.as_deref().map(anonymize_text);
    cloned.uninstall_string = cloned.uninstall_string.as_deref().map(anonymize_text);
    cloned.display_icon = cloned.display_icon.as_deref().map(anonymize_text);
    cloned.icon_cache_path = None;
    for entry in &mut cloned.startup_entries {
        entry.name = anonymize_text(&entry.name);
        entry.command = anonymize_text(&entry.command);
    }
    cloned
}

/// Retourne une copie anonymisée complète d'un `InventorySnapshot` prête pour un export sûr.
pub fn anonymize_snapshot(snapshot: &InventorySnapshot) -> InventorySnapshot {
    InventorySnapshot {
        items: snapshot.items.iter().map(anonymize_item).collect(),
        drives: snapshot.drives.clone(),
        scanned_at_ms: snapshot.scanned_at_ms,
        scan_duration_ms: snapshot.scan_duration_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anonymizes_localappdata_appdata_and_userprofile() {
        let local = Some("C:\\Users\\Alice\\AppData\\Local");
        let roaming = Some("C:\\Users\\Alice\\AppData\\Roaming");
        let profile = Some("C:\\Users\\Alice");

        assert_eq!(
            anonymize_text_with_roots(
                "C:\\Users\\Alice\\AppData\\Local\\Programs\\VS Code",
                local,
                roaming,
                profile
            ),
            "%LOCALAPPDATA%\\Programs\\VS Code"
        );
        assert_eq!(
            anonymize_text_with_roots(
                "c:\\users\\alice\\appdata\\roaming\\itch\\apps\\game",
                local,
                roaming,
                profile
            ),
            "%APPDATA%\\itch\\apps\\game"
        );
        assert_eq!(
            anonymize_text_with_roots("C:\\Users\\Alice\\scoop\\apps\\rg", local, roaming, profile),
            "%USERPROFILE%\\scoop\\apps\\rg"
        );
        assert_eq!(
            anonymize_text_with_roots(
                "\"C:\\Users\\Alice\\AppData\\Local\\Programs\\App\\unins000.exe\" /SILENT",
                local,
                roaming,
                profile
            ),
            "\"%LOCALAPPDATA%\\Programs\\App\\unins000.exe\" /SILENT"
        );
    }

    #[test]
    fn anonymizes_generic_user_paths_and_preserves_public_dirs() {
        assert_eq!(
            anonymize_text_with_roots("D:\\Users\\Bob\\Tools\\App", None, None, None),
            "%USERPROFILE%\\Tools\\App"
        );
        assert_eq!(
            anonymize_text_with_roots("C:\\Users\\Public\\Games", None, None, None),
            "C:\\Users\\Public\\Games"
        );
        assert_eq!(
            anonymize_text_with_roots("C:\\Program Files\\7-Zip", None, None, None),
            "C:\\Program Files\\7-Zip"
        );
    }

    #[test]
    fn anonymizes_macos_home_paths() {
        assert_eq!(
            anonymize_text_with_roots("/Users/alice/Applications/Foo.app", None, None, None),
            "~/Applications/Foo.app"
        );
        assert_eq!(
            anonymize_text_with_roots("open \"/Users/bob\" now", None, None, None),
            "open \"~\" now"
        );
        // Dossier partagé et chemins qui ne commencent pas par /Users : inchangés.
        assert_eq!(
            anonymize_text_with_roots("/Users/Shared/Data", None, None, None),
            "/Users/Shared/Data"
        );
        assert_eq!(
            anonymize_text_with_roots("/Volumes/Backup/Users/alice", None, None, None),
            "/Volumes/Backup/Users/alice"
        );
        // Profil courant hors de /Users (HOME) : remplacé par `~` dans anonymize_text.
        assert_eq!(
            replace_ascii_case_insensitive("/private/home/carol/x", "/private/home/carol", "~"),
            "~/x"
        );
    }

    #[test]
    fn never_leaks_spaced_account_name_or_forward_slash_paths_in_export() {
        let local = Some("C:\\Users\\Jean Dupont\\AppData\\Local");
        let roaming = Some("C:\\Users\\Jean Dupont\\AppData\\Roaming");
        let profile = Some("C:\\Users\\Jean Dupont");

        assert_eq!(
            anonymize_text_with_roots(
                "C:\\Users\\Jean Dupont\\AppData\\Local\\Programs\\Tool",
                local,
                roaming,
                profile
            ),
            "%LOCALAPPDATA%\\Programs\\Tool"
        );
        assert_eq!(
            anonymize_text_with_roots(
                "C:/Users/Jean Dupont/AppData/Roaming/MyApp/bin",
                local,
                roaming,
                profile
            ),
            "%APPDATA%/MyApp/bin"
        );
        // Même sans racines injectées, le motif générique gère l'espace et les barres `/`
        let generic = anonymize_text_with_roots(
            "D:/Users/Jean Dupont/Portable/Tool/app.exe",
            None,
            None,
            None,
        );
        assert_eq!(generic, "%USERPROFILE%/Portable/Tool/app.exe");
        assert!(!generic.contains("Jean"));
        assert!(!generic.contains("Dupont"));

        // Même dans un message d'erreur mentionnant le nom du compte
        let err_msg = anonymize_text_with_roots(
            "Accès refusé pour Jean Dupont sur C:\\Users\\Jean Dupont\\Tools",
            local,
            roaming,
            profile,
        );
        assert!(!err_msg.contains("Jean"));
        assert!(!err_msg.contains("Dupont"));
    }
}
