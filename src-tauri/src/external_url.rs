//! Opens the links of a note with the system: the browser, or another app.
//!
//! The one list of links that may leave the app, for desktop and Android.
//! Anyone who can write into a note picks its links, so a scheme belongs here
//! only if its app shows a note, a source or a task, and never if it can run a
//! command or open any file, as `file:` and `vscode:` can.

use tauri::AppHandle;
use tauri_plugin_shell::ShellExt;

use crate::error::CommandResult;

const OPENED: &[&str] = &[
    "https://",
    "http://",
    "mailto:",
    "tel:",
    // Sources
    "zotero://",
    "x-devonthink-item://",
    // Notes
    "obsidian://",
    "logseq://",
    "joplin://",
    "bear://",
    "evernote://",
    // Tasks
    "things://",
    "todoist://",
];

/// `url` as the system gets it, or `None` for a link that stays in the app.
/// An address needs no space or quote, and either could end the argument that
/// a launcher or the other app's own command line takes it as. A dialer may
/// read the digits of a `%20`, so a phone number loses its spaces.
fn to_open(url: &str) -> Option<String> {
    let start = OPENED.iter().find(|start| {
        url.get(..start.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(start))
    })?;
    if url.contains(char::is_control) {
        return None;
    }
    let space = if *start == "tel:" { "" } else { "%20" };
    Some(url.replace(' ', space).replace('"', "%22"))
}

#[tauri::command]
pub async fn open_external_url(app: AppHandle, url: String) -> CommandResult<()> {
    let Some(url) = to_open(&url) else {
        return Err("links of this kind do not open outside the app".into());
    };
    #[allow(deprecated)]
    app.shell()
        .open(url, None)
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::to_open;

    #[test]
    fn opens_web_mail_and_phone_links_and_known_apps() {
        for url in [
            "https://example.com/a",
            "http://example.com",
            "mailto:someone@example.com",
            "tel:+4930123456",
            "zotero://select/library/items/ABCD1234",
            "ZOTERO://select/library/items/ABCD1234",
            "x-devonthink-item://1234-5678",
            "obsidian://open?vault=a&file=b",
            "logseq://graph/a?page=b",
            "joplin://x-callback-url/openNote?id=1",
            "bear://x-callback-url/open-note?id=1",
            "evernote:///view/1/s1/2/2/",
            "things:///show?id=1",
            "todoist://task?id=1",
        ] {
            assert_eq!(to_open(url).as_deref(), Some(url));
        }
    }

    #[test]
    fn opens_nothing_else() {
        for url in [
            "",
            "notes/a.md",
            "/etc/passwd",
            "--version",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "vscode://file/etc/passwd",
            "ms-msdt:/id",
            "intent://a#Intent;end",
            "zotero:select/items/1",
            "zotero:/select/items/1",
            "zotero",
            "zoterox://select",
            "zotero-x://select",
            "zotero.x://select",
            "x-zotero://select",
            "x-devonthink://a",
            " https://example.com",
            "höttps://example.com",
            "https://example.com\nfile:///etc/passwd",
        ] {
            assert_eq!(to_open(url), None, "{url}");
        }
    }

    #[test]
    fn hands_over_one_argument() {
        assert_eq!(
            to_open(r#"obsidian://open?file=a b" --x"#).as_deref(),
            Some("obsidian://open?file=a%20b%22%20--x")
        );
        assert_eq!(
            to_open("tel:+49 30 123456").as_deref(),
            Some("tel:+4930123456")
        );
    }
}
