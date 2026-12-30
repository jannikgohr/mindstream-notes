//! Delivers note events to plugins in the backend. Mirror of
//! `src/lib/plugins/note-events.ts`; the cursor and settling rules are shared
//! in `storage-core`'s `note_events`.

use std::path::Path;
use std::time::{Duration, Instant};

use mindstream_storage_core::note_events;
use tauri::{AppHandle, Manager};

use super::{
    discovery, load_runnable, manifest, run_export_about, settings, snapshot, PERM_NOTES_WATCH,
};
use crate::db::Db;
use crate::error::AppResult;

/// `TICK_MS` and `BATCH` in note-events.ts.
const TICK: Duration = Duration::from_secs(1);
const BATCH: u32 = 50;

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut idle = None;
        loop {
            tokio::time::sleep(TICK).await;
            if let Err(err) = deliver(&app, &mut idle).await {
                log::debug!("[plugins] note events paused: {err}");
            }
        }
    });
}

/// Everything that can bring a new event: the notes, the plugins and their
/// settings are in the database, the settings of this device are in files.
#[derive(PartialEq)]
struct Reading {
    database: snapshot::Written,
    device: settings::DeviceFiles,
}

fn reading(conn: &rusqlite::Connection, root: &Path) -> AppResult<Reading> {
    Ok(Reading {
        database: snapshot::written(conn)?,
        device: settings::device_files(root),
    })
}

/// Left by a pass that had nothing to deliver. Passes are skipped while the
/// reading taken before it stays the same, until a note in it has settled.
struct Idle {
    at: Reading,
    settles: Option<Instant>,
}

impl Idle {
    fn holds(&self, now: &Reading, time: Instant) -> bool {
        self.at == *now && self.settles.is_none_or(|settles| time < settles)
    }
}

struct Subscription {
    plugin_id: String,
    event: manifest::NoteEventDecl,
    settings: serde_json::Value,
}

/// Enabled, approved plugins granted `notes.watch`. A plugin waiting for
/// approval keeps its cursor until it can run again, and makes the flag false.
fn subscriptions(app: &AppHandle) -> AppResult<(Vec<Subscription>, bool)> {
    let db = app.state::<Db>();
    let third_party_dir = discovery::third_party_plugins_dir(app)?;
    let root = crate::paths::app_data_root(app)?;
    let vault = crate::paths::app_data_dir(app)?;
    db.with_conn(|conn| {
        let mut out = Vec::new();
        let mut complete = true;
        for record in super::list(conn)? {
            if !record.enabled
                || !record
                    .granted_permissions
                    .iter()
                    .any(|p| p == PERM_NOTES_WATCH)
            {
                continue;
            }
            let Ok((_, plugin)) = load_runnable(conn, &third_party_dir, &record.id, None) else {
                complete = false;
                continue;
            };
            let values = settings::with_defaults(
                &plugin,
                settings::effective(&root, &vault, conn, &plugin)?,
            );
            let mut settings = serde_json::to_value(values)
                .map_err(|e| crate::error::AppError::InvalidArg(e.to_string()))?;
            // Becoming the active recognizer starts the cursor over, as a
            // settings change does. `$` keeps it apart from setting ids.
            if record
                .granted_permissions
                .iter()
                .any(|p| p == mindstream_plugin_runtime::host::PERM_INK_WRITE)
            {
                let active = mindstream_storage_core::handwriting::active_recognizer(conn)?;
                settings["$activeRecognizer"] =
                    serde_json::Value::Bool(active.as_deref() == Some(record.id.as_str()));
            }
            for event in &plugin.manifest.contributes.note_events {
                out.push(Subscription {
                    plugin_id: record.id.clone(),
                    event: event.clone(),
                    settings: settings.clone(),
                });
            }
        }
        Ok((out, complete))
    })
}

fn runnable(app: &AppHandle, plugin_id: &str) -> bool {
    let Ok(third_party_dir) = discovery::third_party_plugins_dir(app) else {
        return false;
    };
    app.state::<crate::vault_jobs::Jobs>().enter().is_ok()
        && app
            .state::<Db>()
            .with_conn(|conn| load_runnable(conn, &third_party_dir, plugin_id, None))
            .is_ok()
}

/// One pass over every subscription. A handler that fails still moves the
/// cursor: the event was delivered, and retrying it would block the plugin.
async fn deliver(app: &AppHandle, idle: &mut Option<Idle>) -> AppResult<()> {
    // Held for the pass, so pausing vault work waits for it, and a paused
    // vault skips the pass instead of failing every event.
    let Ok(_job) = app.state::<crate::vault_jobs::Jobs>().enter() else {
        return Ok(());
    };
    let db = app.state::<Db>();
    let root = crate::paths::app_data_root(app)?;
    // Read before the pass, so a write during it brings another one.
    let at = db.with_conn(|conn| reading(conn, &root))?;
    if idle
        .as_ref()
        .is_some_and(|idle| idle.holds(&at, Instant::now()))
    {
        return Ok(());
    }
    *idle = None;
    let (subscriptions, mut nothing_left) = subscriptions(app)?;
    let mut settles: Option<Instant> = None;
    for Subscription {
        plugin_id,
        event,
        settings,
    } in subscriptions
    {
        let pending = db.with_conn(|conn| {
            Ok(note_events::pending(
                conn,
                &plugin_id,
                &event.export,
                &settings,
                event.note_kinds.as_deref(),
                event.settle_ms.unwrap_or(0),
                BATCH,
            )?)
        })?;
        nothing_left &= pending.changes.is_empty();
        if let Some(left) = pending.settles_in {
            let end = Instant::now() + Duration::from_millis(left.into());
            settles = Some(settles.map_or(end, |settles| settles.min(end)));
        }
        for change in pending.changes {
            let input = serde_json::to_value(&change)
                .map_err(|e| crate::error::AppError::InvalidArg(e.to_string()))?;
            let subject = Some((change.note_id.clone(), None));
            match run_export_about(app, plugin_id.clone(), event.export.clone(), input, subject)
                .await
            {
                Ok((_, effects)) => {
                    // A full queue keeps the event until there is room.
                    if !super::jobs::apply_effects(app, &plugin_id, effects)? {
                        break;
                    }
                }
                Err(err) => {
                    // The export never ran: the plugin was turned off or needs
                    // approval, or vault work paused. Keep the event for later.
                    if !runnable(app, &plugin_id) {
                        break;
                    }
                    log::warn!(
                        "[plugins] {plugin_id} {} failed for {}: {err}",
                        event.export,
                        change.note_id
                    );
                }
            }
            db.with_conn(|conn| {
                Ok(note_events::commit(
                    conn,
                    &plugin_id,
                    &event.export,
                    &pending.generation,
                    change.revision,
                )?)
            })?;
        }
    }
    if nothing_left {
        *idle = Some(Idle { at, settles });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Vault {
        dir: tempfile::TempDir,
        db: Db,
    }

    impl Vault {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = Db::open(&dir.path().join("mindstream.db")).unwrap();
            Self { dir, db }
        }

        fn reading(&self) -> Reading {
            self.db
                .with_conn(|conn| reading(conn, self.dir.path()))
                .unwrap()
        }

        fn execute(&self, sql: &str) {
            self.db
                .with_conn(|conn| Ok(conn.execute(sql, [])?))
                .unwrap();
        }
    }

    const NEW_NOTE: &str =
        "INSERT INTO notes (id, title, body, created, modified) VALUES ('n', 'N', '', 1, 1)";

    #[test]
    fn no_pass_runs_while_nothing_is_written() {
        let vault = Vault::new();
        let idle = Idle {
            at: vault.reading(),
            settles: None,
        };
        vault.db.with_conn(crate::plugins::list).unwrap();

        assert!(idle.holds(&vault.reading(), Instant::now()));
    }

    #[test]
    fn anything_that_can_bring_an_event_ends_the_rest() {
        let vault = Vault::new();
        let elsewhere = Db::open(&vault.dir.path().join("mindstream.db")).unwrap();
        let write_elsewhere = || {
            elsewhere
                .with_conn(|conn| Ok(conn.execute("UPDATE notes SET title = 'Pulled'", [])?))
                .unwrap();
        };
        let save = |name: &str, text: &str| {
            std::fs::write(vault.dir.path().join(name), text).unwrap();
        };
        let cases: [(&str, &dyn Fn()); 6] = [
            ("a new note", &|| vault.execute(NEW_NOTE)),
            ("a write by another connection", &write_elsewhere),
            ("a plugin or its settings", &|| {
                vault.execute(
                    "INSERT INTO plugin_settings (plugin_id, key, value, updated_at) VALUES ('p', 'k', '1', 1)",
                )
            }),
            ("the first setting of this device", &|| {
                save("plugin-settings.json", "{}")
            }),
            ("a changed setting of this device", &|| {
                save("plugin-settings.json", "[]")
            }),
            ("a secret", &|| save("plugin-secrets.json", "{}")),
        ];
        for (what, change) in cases {
            let idle = Idle {
                at: vault.reading(),
                settles: None,
            };
            change();
            assert!(!idle.holds(&vault.reading(), Instant::now()), "{what}");
        }
    }

    #[test]
    fn a_pass_runs_once_the_note_has_settled() {
        let vault = Vault::new();
        let settles = Instant::now() + Duration::from_secs(5);
        let idle = Idle {
            at: vault.reading(),
            settles: Some(settles),
        };

        assert!(idle.holds(&vault.reading(), settles - Duration::from_millis(1)));
        assert!(!idle.holds(&vault.reading(), settles));
    }
}
