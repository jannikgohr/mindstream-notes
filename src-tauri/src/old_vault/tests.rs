use super::*;
use crate::profiles::{Index, Profile};

fn vault(root: &Path, id: &str) -> (Profile, std::path::PathBuf) {
    let dir = crate::profiles::profile_dir(root, id);
    std::fs::create_dir_all(&dir).unwrap();
    let profile = Profile {
        id: id.into(),
        name: format!("Vault {id}"),
        created_at: "2026-01-01T00:00:00Z".into(),
        color: None,
    };
    (profile, dir.join("mindstream.db"))
}

fn old(path: &Path, version: u32, extra: &str) {
    let old = old_vault::old_database_for_tests(path, version);
    old.execute_batch(extra).unwrap();
}

const NOTE: &str = "INSERT INTO notes (id, title, body, created, modified)
    VALUES ('n1', 'Kept', 'Old body', '2025-01-01T00:00:00Z', '2025-01-01T00:00:00Z');";

fn status(path: &Path) -> (Lineage, Option<String>) {
    let conn = Connection::open(path).unwrap();
    (lineage(&conn).unwrap(), old_vault::pending(&conn).unwrap())
}

/// One start imports every 0.4 vault on the device, not only the one whose
/// window opens, and keeps each result until a window dismisses them. A vault
/// that is too old, fails or is held elsewhere does not stop the others.
#[test]
fn one_start_imports_every_old_vault_and_reports_each() {
    let root = std::env::temp_dir().join(format!("ms-old-vaults-{}", uuid::Uuid::new_v4()));
    let (a, a_db) = vault(&root, "a");
    old(&a_db, 41, NOTE);
    let (b, b_db) = vault(&root, "b");
    old(
        &b_db,
        35,
        &format!(
            "{NOTE}
             INSERT INTO collections (id, parent_collection_id, name, position, created, modified, share_id)
             VALUES ('f1', NULL, 'Team', 0, 1, 1, 'S1');"
        ),
    );
    let (too_old, too_old_db) = vault(&root, "too-old");
    old(&too_old_db, 30, "");
    let (broken, broken_db) = vault(&root, "broken");
    old(&broken_db, 41, "DROP TABLE notes;");
    let (held, held_db) = vault(&root, "held");
    old(&held_db, 41, NOTE);
    let (current, current_db) = vault(&root, "current");
    drop(Db::open(&current_db).unwrap());
    let index = Index {
        active: "a".into(),
        profiles: vec![a, b, too_old, broken, held, current],
    };

    let owner =
        crate::storage_locks::VaultLock::acquire(&crate::profiles::profile_dir(&root, "held"))
            .unwrap();
    crate::profiles::save(&root, &index).unwrap();
    import_all(&root);
    drop(owner);

    for path in [&a_db, &b_db, &too_old_db] {
        assert_eq!(status(path), (Lineage::Current, None), "{}", path.display());
    }
    assert!(matches!(status(&broken_db), (Lineage::Current, Some(_))));
    assert_eq!(status(&held_db).0, Lineage::Obsolete, "left to its owner");

    let results = results(&root, "a", false);
    let summary: Vec<_> = results
        .iter()
        .map(|result| match &result.outcome {
            Outcome::Imported {
                notes,
                shared_folders,
                ..
            } => format!("{} imported {notes} {shared_folders:?}", result.vault),
            Outcome::TooOld { version, .. } => format!("{} too old {version}", result.vault),
            Outcome::Failed { retry, .. } => format!("{} failed retry={retry}", result.vault),
        })
        .collect();
    assert_eq!(
        summary,
        [
            "Vault a imported 1 []",
            "Vault b imported 1 [\"Team\"]",
            "Vault too-old too old 30",
            "Vault broken failed retry=true",
        ]
    );
    for result in &results {
        if let Outcome::Imported { source, .. } = &result.outcome {
            assert!(Path::new(source).is_file(), "{source}");
        }
    }
    assert_eq!(
        super::results(&root, "a", false),
        results,
        "kept until dismissed"
    );
    dismiss_results(&root).unwrap();
    assert!(super::results(&root, "a", false).is_empty());

    // The next start tries the failed vault again and imports the one that
    // was held, and leaves the others alone.
    import_all(&root);
    let again: Vec<_> = super::results(&root, "a", false)
        .into_iter()
        .map(|result| result.vault_id)
        .collect();
    assert_eq!(again, ["broken", "held"]);
    assert_eq!(status(&held_db), (Lineage::Current, None));
    std::fs::remove_dir_all(&root).ok();
}

/// Results not taken yet survive the next start. The window of a vault that
/// still waits for its own import leaves that vault's result out, because
/// its own import reports it.
#[test]
fn results_wait_for_a_window_and_skip_the_vault_that_imports_itself() {
    let root = std::env::temp_dir().join(format!("ms-old-vaults-{}", uuid::Uuid::new_v4()));
    let failed = |id: &str| VaultOutcome {
        vault_id: id.into(),
        vault: id.into(),
        outcome: Outcome::Failed {
            source: "x".into(),
            message: "m".into(),
            retry: true,
        },
    };
    save_results(&root, vec![failed("a"), failed("b")]).unwrap();
    save_results(&root, vec![failed("b"), failed("c")]).unwrap();
    let ids: Vec<_> = results(&root, "b", true)
        .into_iter()
        .map(|result| result.vault_id)
        .collect();
    assert_eq!(ids, ["a", "c"]);
    std::fs::remove_dir_all(&root).ok();
}
