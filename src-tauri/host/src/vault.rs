//! A vault opened without the app's windows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::db::Db;
use crate::environment::Environment;
use crate::error::{AppError, AppResult};
use crate::profiles;
use crate::session::SessionStore;
use crate::sync::scheduler::{apply_sync_schedule, SyncScheduler};
use crate::sync::{Directories, News, Vault};
use crate::ui_settings::{self, BrowserState};
use crate::vault_jobs::{Jobs, Pause};

/// The app has to open this vault once before anything else may.
pub const REASON_OPEN_IN_APP_FIRST: &str = "open_in_app_first";

const CLOSE_TIMEOUT: Duration = Duration::from_secs(20);

struct Open {
    root: PathBuf,
    directory: PathBuf,
    id: String,
    credential_service: String,
    db: Db,
    jobs: Jobs,
    scheduler: SyncScheduler,
}

#[derive(Clone)]
pub struct OpenVault(Arc<Open>);

impl OpenVault {
    /// Open the vault `id`, which no other process may have open.
    pub fn open(environment: &Environment, id: &str) -> AppResult<Self> {
        let root = &environment.root;
        let ownership = profiles::resolve_worker(root, id)?;
        let directory = ownership.directory.clone();
        ensure_settled(root, &directory)?;
        let database = directory.join("mindstream.db");
        if !database.try_exists()? {
            ui_settings::initialize_from(root, &directory, id, BrowserState::default(), None)?;
        }
        Ok(Self(Arc::new(Open {
            root: root.clone(),
            id: id.to_string(),
            credential_service: environment.credential_service.clone(),
            db: Db::open_owned(&database, ownership)?,
            directory,
            jobs: Jobs::default(),
            scheduler: SyncScheduler::new(),
        })))
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// Sync as often as the vault's settings say.
    pub fn follow_sync_settings(&self) -> AppResult<()> {
        let settings = ui_settings::access(&self.0.root, &self.0.directory, None)?;
        let (enabled, seconds, live) = schedule(
            settings.value("account.syncEnabled"),
            settings.value("account.syncInterval"),
        );
        apply_sync_schedule(&self.0.scheduler, enabled, seconds, live)
    }

    /// Stop what runs and let nothing else start. Blocking.
    pub fn close(&self) -> AppResult<()> {
        let pause = self.0.jobs.pause()?;
        pause.wait(CLOSE_TIMEOUT)?;
        Pause::commit_all(vec![pause])
    }
}

/// What the app does when it opens a vault and nothing else can do: moving the
/// settings of an older version out of the web view, and putting a restored
/// backup in place.
fn ensure_settled(root: &Path, directory: &Path) -> AppResult<()> {
    let has_database = |vault: &Path| vault.join("mindstream.db").try_exists();
    let refused = |message: &str| {
        Err(AppError::Refused {
            reason: REASON_OPEN_IN_APP_FIRST,
            message: message.into(),
        })
    };
    if directory.join("pending-restore.flag").try_exists()? {
        return refused("a backup waits to be restored into this vault; open it in the app once");
    }
    let device_settings = root.join("ui-settings.json").try_exists()?;
    let mut unsettled =
        has_database(directory)? && !directory.join("content-settings.json").try_exists()?;
    if !device_settings {
        for profile in profiles::load(root)?.into_iter().flat_map(|i| i.profiles) {
            unsettled |= has_database(&profiles::profile_dir(root, &profile.id))?;
        }
    }
    if unsettled {
        return refused("this vault is from an older version; open it in the app once");
    }
    Ok(())
}

/// The sync settings as the scheduler takes them: on, seconds, live. The app's
/// windows do the same, see `INTERVAL_SECS` in `AppLayout.svelte`.
fn schedule(enabled: Option<&Value>, interval: Option<&Value>) -> (bool, u64, bool) {
    let seconds = match interval.and_then(Value::as_str) {
        Some("1m") => 60,
        Some("5m") => 300,
        Some("15m") => 900,
        Some("manual") => return (false, 0, false),
        _ => 30,
    };
    let enabled = enabled.and_then(Value::as_bool).unwrap_or(true);
    (enabled, seconds, seconds == 30)
}

impl Vault for OpenVault {
    fn db(&self) -> &Db {
        &self.0.db
    }

    fn jobs(&self) -> &Jobs {
        &self.0.jobs
    }

    fn scheduler(&self) -> &SyncScheduler {
        &self.0.scheduler
    }

    fn session(&self) -> AppResult<SessionStore> {
        Ok(SessionStore::new(
            &self.0.directory,
            &self.0.id,
            &self.0.credential_service,
        ))
    }

    fn tell(&self, news: News<'_>) {
        match news {
            News::Completed(event) => log::info!(
                "[sync] done: {} notes and {} folders came, {} notes and {} folders went",
                event.report.notes_pulled,
                event.report.folders_pulled,
                event.report.notes_pushed,
                event.report.folders_pushed,
            ),
            News::Failed(err) => log::error!("[sync] failed: {err}"),
            News::SessionEnded(info) => log::error!(
                "[sync] {} signed {} out; sign in again",
                info.server_url,
                info.username
            ),
            News::Invitations => {
                log::info!("[sharing] the invitations to shared folders may have changed")
            }
            News::Settings => {
                if let Err(err) = self.follow_sync_settings() {
                    log::warn!("[sync] could not read the sync settings: {err}");
                }
            }
            // What says so writes it to the log itself.
            News::Edited(_)
            | News::Running(_)
            | News::Pulled { .. }
            | News::Unreachable(_)
            | News::Incompatible(_) => {}
        }
    }

    fn directories(&self) -> AppResult<Directories> {
        Ok(Directories {
            root: self.0.root.clone(),
            vault: self.0.directory.clone(),
            vault_id: self.0.id.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::Kind;
    use serde_json::json;

    fn environment() -> Environment {
        let root = std::env::temp_dir().join(format!("ms-open-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        Environment {
            kind: Kind::Test,
            root: std::fs::canonicalize(root).unwrap(),
            credential_service: "disposable-service".into(),
        }
    }

    #[test]
    fn a_new_vault_opens_with_its_settings_and_only_once() {
        let environment = environment();
        let profile = profiles::add_profile(&environment.root, "Agent").unwrap();
        let vault = OpenVault::open(&environment, &profile.id).unwrap();
        vault.follow_sync_settings().unwrap();
        assert!(vault.scheduler().is_enabled());
        let busy = OpenVault::open(&environment, &profile.id).err().unwrap();
        assert!(crate::storage_locks::VaultLock::is_busy_error(&busy));
        vault.close().unwrap();
        drop(vault);
        // The second time the settings are there.
        OpenVault::open(&environment, &profile.id).unwrap();
        std::fs::remove_dir_all(&environment.root).unwrap();
    }

    #[test]
    fn a_vault_only_the_app_can_move_on_is_left_alone() {
        let environment = environment();
        let root = &environment.root;
        let old = profiles::add_profile(root, "Old").unwrap();
        let new = profiles::add_profile(root, "New").unwrap();
        let old_dir = profiles::profile_dir(root, &old.id);
        drop(Db::open(&old_dir.join("mindstream.db")).unwrap());
        // The device's settings are still in the old vault's web view, so a
        // new vault may not start them either.
        for id in [&old.id, &new.id] {
            let refused = OpenVault::open(&environment, id).err().unwrap();
            assert!(matches!(
                refused,
                AppError::Refused {
                    reason: REASON_OPEN_IN_APP_FIRST,
                    ..
                }
            ));
        }
        assert!(!root.join("ui-settings.json").exists());

        std::fs::remove_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(
            profiles::profile_dir(root, &new.id).join("pending-restore.flag"),
            b"",
        )
        .unwrap();
        assert!(OpenVault::open(&environment, &new.id).is_err());
        assert!(OpenVault::open(&environment, &old.id).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_sync_settings_become_a_schedule() {
        let of = |enabled: Value, interval: &str| schedule(Some(&enabled), Some(&json!(interval)));
        assert_eq!(schedule(None, None), (true, 30, true));
        assert_eq!(of(json!(true), "live"), (true, 30, true));
        assert_eq!(of(json!(true), "5m"), (true, 300, false));
        assert!(!of(json!(false), "live").0);
        assert!(!of(json!(true), "manual").0);
    }
}
