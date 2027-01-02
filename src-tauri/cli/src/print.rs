//! The answers as text. With `--json` they are printed as they are.

use mindstream_host::error::AppError;
use serde_json::{json, Value};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

/// A fingerprint, which comes in lines, on one.
fn digits(key: &Value, of: &str) -> String {
    text(key, of)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn error(err: &AppError) -> Value {
    let reason = match err {
        AppError::Refused { reason, .. } => Some(*reason),
        AppError::ServerRefused { reason, .. } | AppError::OverLimit { reason, .. } => {
            Some(reason.as_str())
        }
        _ => None,
    };
    json!({ "reason": reason, "message": err.to_string() })
}

pub fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

pub fn vaults(value: &Value) -> String {
    let line = |vault: &Value| {
        let mark = if vault["id"] == value["active"] {
            "*"
        } else {
            " "
        };
        format!("{mark} {}  {}", text(vault, "id"), text(vault, "name"))
    };
    let lines: Vec<_> = list(value, "vaults").iter().map(line).collect();
    lines.join("\n")
}

pub fn status(value: &Value) -> String {
    let account = match &value["account"] {
        Value::Null => "none, the vault is only on this device".to_string(),
        account => {
            let missing = if value["signed_in"] == json!(true) {
                ""
            } else {
                " (the session's key is missing; log out and in again)"
            };
            format!(
                "{} on {}{missing}",
                text(account, "username"),
                text(account, "server_url")
            )
        }
    };
    let waiting = match value["changes_to_send"].as_bool() {
        Some(true) if !value["account"].is_null() => "\nSome changes are not synced yet.",
        _ => "",
    };
    format!(
        "Vault:   {} ({})\nAccount: {account}\nNotes:   {} in {} folders{waiting}",
        text(&value["vault"], "name"),
        text(&value["vault"], "id"),
        value["notes"],
        value["folders"],
    )
}

pub fn signed_in(value: &Value) -> String {
    let account = &value["account"];
    let mut lines = format!(
        "Signed in as {} on {}.",
        text(account, "username"),
        text(account, "server_url")
    );
    if let Some(key) = value["recovery_key"].as_str() {
        lines += &format!(
            "\n\nRecovery key, shown only now:\n\n    {key}\n\nWithout it, a forgotten password loses the account's notes."
        );
    }
    lines
}

pub fn synced(value: &Value) -> String {
    format!(
        "Synced: {} notes and {} folders came, {} notes and {} folders went.",
        value["notes_pulled"],
        value["folders_pulled"],
        value["notes_pushed"],
        value["folders_pushed"],
    )
}

pub fn shares(value: &Value) -> String {
    let invitation = |share: &Value| {
        let access = match text(share, "access_level") {
            "read_only" => "can view",
            "read_write" => "can edit",
            _ => "can manage",
        };
        let key = &share["sender_key"];
        let shown = match text(key, "standing") {
            "changed" => format!(
                "{}\n  WARNING: not the key this device knows, which was {}",
                digits(key, "fingerprint"),
                digits(key, "known_fingerprint")
            ),
            "known" => format!("{} (known)", digits(key, "fingerprint")),
            _ => format!("{} (new)", digits(key, "fingerprint")),
        };
        format!(
            "{}\n  Folder: {} ({access})\n  From:   {}\n  Key:    {shown}",
            text(share, "invitation_id"),
            share["name"].as_str().unwrap_or("(no name)"),
            share["sender_username"].as_str().unwrap_or("(not named)"),
        )
    };
    let mut parts: Vec<_> = list(value, "invitations").iter().map(invitation).collect();
    if parts.is_empty() {
        parts.push("No invitations.".into());
    } else {
        parts.push(
            "Compare each key with its sender before you accept: their app shows it \
             under Settings, Account."
                .into(),
        );
    }
    parts.push(format!(
        "Your own key: {}",
        digits(value, "own_fingerprint")
    ));
    parts.join("\n\n")
}

fn place(note: &Value) -> String {
    match note["folder"].as_str() {
        Some(folder) => format!("{folder}/{}", text(note, "title")),
        None => text(note, "title").into(),
    }
}

/// What was done to a note, and its ID for the next command.
pub fn note(done: &str, note: &Value) -> String {
    format!("{done} {}  {}", text(note, "id"), place(note))
}

pub fn content(note: &Value) -> String {
    let mut shown = text(note, "content").trim_end_matches('\n').to_string();
    if let Some(page) = note["next_page"].as_u64() {
        shown += &format!("\n\nThere are more pages. Go on with --from-page {page}");
    }
    shown
}

pub fn notes(value: &Value) -> String {
    let line = |note: &Value| {
        let found = format!("{}  {}", text(note, "id"), place(note));
        match text(note, "snippet") {
            "" => found,
            snippet => format!("{found}\n  {snippet}"),
        }
    };
    let mut lines: Vec<_> = list(value, "notes").iter().map(line).collect();
    if lines.is_empty() {
        return "No notes.".into();
    }
    if let Some(offset) = value["next_offset"].as_u64() {
        lines.push(format!("There are more. Go on with --offset {offset}"));
    }
    if value["more"] == json!(true) {
        lines.push("There are more. Raise --limit to see them.".into());
    }
    lines.join("\n")
}

pub fn folder(folder: &Value) -> String {
    let access = if folder["can_write"] == json!(true) {
        ""
    } else {
        "  (can view)"
    };
    format!("{}  {}{access}", text(folder, "id"), text(folder, "path"))
}

pub fn folders(value: &Value) -> String {
    let lines: Vec<_> = list(value, "folders").iter().map(folder).collect();
    if lines.is_empty() {
        return "No folders.".into();
    }
    lines.join("\n")
}

pub fn settings(value: &Value) -> String {
    let lines: Vec<_> = value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, value)| format!("{id} = {}", plain(value)))
        .collect();
    lines.join("\n")
}

/// Milliseconds since the epoch, as `2027-01-31 09:30 UTC`.
fn time(ms: &Value) -> Option<String> {
    let text = mindstream_storage_core::time::to_rfc3339(ms.as_i64()?);
    Some(format!("{} UTC", text.get(..16)?.replace('T', " ")))
}

fn token(token: &Value) -> String {
    let names = |value: &Value, name: fn(&Value) -> &str| {
        let list = value.as_array().into_iter().flatten().map(name);
        list.collect::<Vec<_>>().join(", ")
    };
    let folders = match &token["folders"] {
        Value::Null => "the whole vault".into(),
        folders => names(folders, |folder| text(folder, "name")),
    };
    format!(
        "{}  {}\n  Vault:     {}\n  Folders:   {folders}\n  May:       {}\n  Created:   {}\n  Last used: {}\n  Expires:   {}",
        text(token, "id"),
        text(token, "name"),
        token["vault"].as_str().unwrap_or_else(|| text(token, "vault_id")),
        names(&token["permissions"], |name| name.as_str().unwrap_or_default()),
        time(&token["created"]).unwrap_or_default(),
        time(&token["last_used"]).unwrap_or_else(|| "never".into()),
        time(&token["expires"]).unwrap_or_else(|| "never".into()),
    )
}

pub fn tokens(value: &Value) -> String {
    let all: Vec<_> = list(value, "tokens").iter().map(token).collect();
    if all.is_empty() {
        return "No tokens.".into();
    }
    all.join("\n\n")
}

/// The token alone on standard output's last line, ready to copy.
pub fn new_token(value: &Value) -> String {
    format!(
        "{}\n\nFor an AI agent, paste this where its program adds an MCP server:\n\n{:#}\n\n\
         The token, shown only now:\n\n{}",
        token(&value["token"]),
        value["mcp_entry"],
        text(value, "secret")
    )
}
