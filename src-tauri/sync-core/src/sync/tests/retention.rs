//! How long an account keeps its trash, against a running sync server, see
//! `space_format`.

use mindstream_storage_core::trash;
use mindstream_storage_core::trash_retention::{self, Retention};

use super::quarantine::{server_url, shared_space, signup, signup_with_key, sync};
use super::space_format::run_ok;
use super::*;

/// A device of `account` whose user picked `own` before signing in.
struct Device<'a> {
    db: std::rc::Rc<Db>,
    account: &'a Account,
    username: &'a str,
}

impl<'a> Device<'a> {
    fn new((account, username): &'a (Account, String), own: Option<u32>) -> Self {
        let db = std::rc::Rc::new(open_memory_for_tests());
        db.with_conn(|c| trash_retention::settle(c, own, true))
            .unwrap();
        Self {
            db,
            account,
            username,
        }
    }

    fn sync(&self) {
        run_ok(&self.db, self.account, self.username);
    }

    fn choose(&self, days: u32) {
        self.db
            .with_conn(|c| {
                let known = trash_retention::get(c)?;
                trash_retention::choose(c, days, known.pick.or(known.days))
            })
            .unwrap();
    }

    fn known(&self) -> Retention {
        self.db.with_conn(trash_retention::get).unwrap()
    }

    /// Put a note in the trash, as if `days` ago.
    fn trash_note(&self, id: &str, days: i64) {
        let at = mindstream_storage_core::time::now_ms() - days * 86_400_000;
        self.db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO notes (id, title, created, modified, trashed_at, moved_at)
                     VALUES (?1, ?1, 1, ?2, ?2, ?2)",
                    params![id, at],
                )?;
                Ok(())
            })
            .unwrap();
    }

    fn sweep(&self) -> Option<u32> {
        self.db
            .with_conn_mut(|c| trash::sweep(c, 30, true))
            .unwrap()
    }

    fn vault(&self) -> Collection {
        let uid = self.db.with_conn(spaces::vault_collection).unwrap();
        let cm = self.account.collection_manager().unwrap();
        cm.fetch(&uid.unwrap(), None).unwrap()
    }

    fn write_record(&self, content: &str) {
        let mut vault = self.vault();
        vault.set_content(content.as_bytes()).unwrap();
        let cm = self.account.collection_manager().unwrap();
        cm.transaction(&vault, None).unwrap();
    }

    fn record(&self) -> String {
        String::from_utf8(self.vault().content().unwrap()).unwrap()
    }
}

/// An account from before 0.5.2: its vault says nothing about trash.
fn older_account(name: &str) -> (Account, String) {
    let account = signup(name);
    let cm = account.0.collection_manager().unwrap();
    let vault = cm
        .create(COLLECTION_TYPE_VAULT, &ItemMetadata::new(), b"")
        .unwrap();
    cm.upload_vault(&vault).unwrap();
    account
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_new_device_keeps_the_trash_another_device_keeps() {
    let account = older_account("trash-keep");
    let a = Device::new(&account, Some(0));
    a.trash_note("old", 40);
    a.sync();

    let b = Device::new(&account, None);
    assert_eq!(b.sweep(), None, "no sync has read the account's value");
    b.sync();
    assert_eq!(b.known().days, Some(0));
    assert_eq!(b.sweep(), None);

    a.choose(30);
    assert_eq!(a.sweep(), None, "the change has not reached the server");
    a.sync();
    b.sync();
    assert_eq!((a.sweep(), b.sweep()), (Some(1), Some(1)));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn an_account_nobody_chose_for_keeps_its_trash_until_one_device_answers() {
    let account = older_account("trash-ask");
    let (a, b) = (Device::new(&account, None), Device::new(&account, None));
    a.trash_note("old", 40);
    a.sync();
    b.sync();
    for device in [&a, &b] {
        let known = device.known();
        assert!(known.read && known.days.is_none() && known.pick.is_none());
        assert_eq!(device.sweep(), None);
    }
    b.choose(30);
    b.sync();
    a.sync();
    assert_eq!(a.known().days, Some(30));
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_new_account_starts_with_thirty_days_or_what_its_first_device_had() {
    for (own, days) in [(None, 30), (Some(7), 7), (Some(0), 0)] {
        let account = signup("trash-new");
        let a = Device::new(&account, own);
        a.sync();
        let known = a.known();
        assert_eq!((known.days, known.pick), (Some(days), None));
        let b = Device::new(&account, None);
        b.sync();
        assert_eq!(b.known().days, Some(days));
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn two_devices_change_the_value_and_the_refused_one_looks_again() {
    let account = signup("trash-race");
    let a = std::rc::Rc::new(Device::new(&account, None));
    let b = Device::new(&account, None);
    a.sync();
    b.sync();

    // The other device's write lands between this one's read and its own.
    for (first, second, stays) in [(90, 7, 90), (7, 0, 0)] {
        a.choose(first);
        b.choose(second);
        let (db, record) = (a.db.clone(), format!(r#"{{"trash_days":{first}}}"#));
        let mut vault = a.vault();
        let cm = account.0.collection_manager().unwrap();
        before_next_commit(move || {
            vault.set_content(record.as_bytes()).unwrap();
            cm.transaction(&vault, None).unwrap();
            db.with_conn(|c| trash_retention::written(c, first))
                .unwrap();
        });
        b.sync();
        assert_eq!(
            b.known().pick,
            Some(second),
            "the server took a stale write"
        );
        assert_eq!(b.sweep(), None);
        b.sync();
        a.sync();
        for device in [&*a, &b] {
            let known = device.known();
            assert_eq!((known.days, known.pick), (Some(stays), None));
        }
    }
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_later_apps_record_is_carried_and_an_unreadable_one_left_alone() {
    let account = signup("trash-later");
    let a = Device::new(&account, None);
    a.sync();
    a.trash_note("older", 100);
    a.write_record(r#"{"trash_days":30,"later":[1]}"#);
    a.choose(90);
    a.sync();
    let record: serde_json::Value = serde_json::from_str(&a.record()).unwrap();
    assert_eq!(record, serde_json::json!({"trash_days": 90, "later": [1]}));

    for record in ["not json", "[]", r#"{"trash_days":"soon"}"#] {
        a.write_record(record);
        let b = Device::new(&account, Some(7));
        b.trash_note("old", 40);
        // An unchanged record is no readable one: `a` had read it before.
        for device in [&b, &b, &a, &a] {
            device.sync();
            assert!(!device.known().read);
            assert_eq!(device.sweep(), None);
        }
        assert_eq!(b.record(), record);
    }
}

/// Deleting it for good with the notes that are here would leave the rest at
/// the top, out of the trash.
#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_trashed_folder_stays_until_a_sync_has_brought_all_its_notes() {
    for (shared, paused) in [(false, false), (true, false), (true, true)] {
        let (account, username, key) = signup_with_key("trash-half");
        let account = (account, username);
        let (a, b) = (Device::new(&account, None), Device::new(&account, None));
        let scope = if shared {
            shared_space(&a.db, &account.0, &account.1, "T")
        } else {
            "vault".into()
        };
        a.sync();
        b.sync();
        let at = mindstream_storage_core::time::now_ms() - 40 * 86_400_000;
        a.db.with_conn(|c| {
            c.execute(
                "INSERT INTO collections (id, name, parent_collection_id, space_id, created,
                                          modified, trashed_at, moved_at)
                 VALUES ('F', 'F', ?1, ?2, 1, ?3, ?3, ?3)",
                params![shared.then_some("T"), scope, at],
            )?;
            for i in 0..60 {
                c.execute(
                    "INSERT INTO notes (id, title, parent_collection_id, space_id, created, modified)
                     VALUES (?1, ?1, 'F', ?2, 1, 1)",
                    params![format!("n{i:02}"), scope],
                )?;
            }
            Ok(())
        })
        .unwrap();
        a.sync();

        let run_sql = |sql: &str| b.db.with_conn(|c| Ok(c.execute_batch(sql)?)).unwrap();
        run_sql(
            "CREATE TRIGGER refuse BEFORE INSERT ON notes
             WHEN (SELECT COUNT(*) FROM notes) = 30
             BEGIN SELECT RAISE(ABORT, 'simulated'); END;",
        );
        // A share that fails doesn't fail the sync.
        assert_eq!(sync(&b.db, &account.0, &account.1).is_ok(), shared);
        assert_eq!(b.sweep(), None, "shared: {shared}");
        run_sql("DROP TRIGGER refuse");
        if shared {
            // Fails again, before the folder comes once more.
            run_sql(
                "CREATE TRIGGER refuse BEFORE INSERT ON spaces
                 BEGIN SELECT RAISE(ABORT, 'simulated'); END;",
            );
            b.sync();
            assert_eq!(b.sweep(), None);
            run_sql("DROP TRIGGER refuse");
        }
        if paused {
            let client = etebase::Client::new_with_format(
                "trash-half-newer",
                &server_url(),
                format::SPACE_FORMAT + 1,
            )
            .unwrap();
            let newer = Account::login_key(client, &account.1, &key).unwrap();
            newer.mindstream().raise_format(&scope).unwrap();
            b.sync();
            assert_eq!(b.sweep(), None, "the share waits for a newer app");
            continue;
        }
        b.sync();
        assert_eq!(b.sweep(), Some(1), "shared: {shared}");
        let left: i64 =
            b.db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?))
                .unwrap();
        assert_eq!(left, 0);
    }
}

const DAY_MS: i64 = 86_400_000;

fn with_clock_off<T>(days: i64, act: impl FnOnce() -> T) -> T {
    use mindstream_storage_core::time::CLOCK_OFF_MS;
    CLOCK_OFF_MS.set(days * DAY_MS);
    let done = act();
    CLOCK_OFF_MS.set(0);
    done
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_clock_that_is_ahead_takes_nothing_from_the_trash() {
    let account = signup("trash-ahead");
    let (a, b) = (Device::new(&account, None), Device::new(&account, None));
    a.sync();
    b.trash_note("fresh", 0);
    b.trash_note("old", 40);
    b.sync();
    with_clock_off(60, || {
        a.sync();
        assert_eq!(a.sweep(), None);
    });
    a.sync();
    assert_eq!(a.sweep(), Some(1), "the clock is right again");
}

#[test]
#[ignore = "needs a development sync server with open signup"]
fn a_note_put_in_the_trash_by_a_clock_that_is_behind_stays_its_days() {
    let account = signup("trash-behind");
    let (a, b) = (Device::new(&account, None), Device::new(&account, None));
    a.sync();
    a.db.with_conn(|c| {
        c.execute(
            "INSERT INTO notes (id, title, created, modified) VALUES ('kept', 'Kept', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    a.sync();
    let last_sync: i64 = a
        .db
        .with_conn(|c| Ok(c.query_row("SELECT synced_at FROM trash_retention", [], |r| r.get(0))?))
        .unwrap();
    with_clock_off(-60, || {
        a.db.with_conn(|c| mindstream_storage_core::notes::trash(c, "kept"))
            .unwrap()
    });
    a.sync();
    b.sync();
    for device in [&a, &b] {
        assert_eq!(device.sweep(), Some(0));
        let trashed_at: Option<i64> = device
            .db
            .with_conn(|c| {
                Ok(
                    c.query_row("SELECT trashed_at FROM notes WHERE id = 'kept'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(trashed_at, Some(last_sync));
    }
}
