//! What the vault menu shows about each vault without opening it. A vault
//! writes its own summary while it is open; the others are as of their last
//! use, and a vault not opened since summaries existed has none.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, CommandError, CommandResult};
use crate::profiles;

const SUMMARY_FILE: &str = "summary.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultSummary {
    /// Notes out of the trash.
    pub notes: u64,
    /// The account the vault syncs with; none for a local-only vault.
    pub sync: Option<SyncSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncSummary {
    pub server_url: String,
    pub username: String,
}

fn write(dir: &Path, summary: &VaultSummary) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(summary)
        .map_err(|e| AppError::InvalidArg(format!("vault summary: {e}")))?;
    crate::atomic_file::write(&dir.join(SUMMARY_FILE), &bytes)?;
    Ok(())
}

/// A summary that is missing or unreadable is left out: it only decorates
/// the menu.
fn read(dir: &Path) -> Option<VaultSummary> {
    serde_json::from_slice(&fs::read(dir.join(SUMMARY_FILE)).ok()?).ok()
}

#[tauri::command]
pub async fn save_vault_summary(app: tauri::AppHandle, summary: VaultSummary) -> CommandResult<()> {
    let dir = crate::paths::app_data_dir(&app)?;
    // The write waits for the disk, and a download changes the count for minutes.
    tauri::async_runtime::spawn_blocking(move || Ok(write(&dir, &summary)?))
        .await
        .map_err(|e| CommandError::task(format!("vault summary task: {e}")))?
}

#[tauri::command]
pub fn vault_summaries(app: tauri::AppHandle) -> CommandResult<HashMap<String, VaultSummary>> {
    use tauri::Manager;
    let root = crate::paths::app_data_root(&app)?;
    let Some(index) = profiles::load(&root)? else {
        return Ok(HashMap::new());
    };
    // The running vault may live elsewhere under a dev or e2e override.
    let active = app.try_state::<crate::paths::ActiveProfile>();
    Ok(index
        .profiles
        .into_iter()
        .filter_map(|profile| {
            let dir = match &active {
                Some(active) if active.id == profile.id => active.dir.clone(),
                _ => profiles::profile_dir(&root, &profile.id),
            };
            Some((profile.id, read(&dir)?))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_summary_reads_as_none_and_a_new_one_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()), None);
        fs::write(dir.path().join(SUMMARY_FILE), b"{\"notes\":").unwrap();
        assert_eq!(read(dir.path()), None);
        let summary = VaultSummary {
            notes: 3,
            sync: Some(SyncSummary {
                server_url: "https://sync.example.com/".into(),
                username: "ann".into(),
            }),
        };
        write(dir.path(), &summary).unwrap();
        assert_eq!(read(dir.path()), Some(summary));
    }
}
