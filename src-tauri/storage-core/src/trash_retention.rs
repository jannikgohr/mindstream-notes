//! How long the account keeps its trash, and what this device knows of it.
//!
//! A purge deletes for good on every device, so while signed in the account
//! decides and not the device. The value is in the vault's record on the
//! server; `sync::retention` reads and writes it there. In days, zero keeps
//! trash forever.

use rusqlite::{params, Connection};
use serde::Serialize;

use crate::error::AppResult;
use crate::time::now_ms;

/// What an account starts with.
pub const DEFAULT_DAYS: u32 = 30;

/// How long a sync's word on the value lasts. Another device may change it
/// while this one is offline.
const READ_LASTS_MS: i64 = 60 * 60 * 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Retention {
    /// The account's value when a sync last read it. `None` while nobody has
    /// chosen one.
    pub days: Option<u32>,
    /// This device's change, until a sync has written it.
    pub pick: Option<u32>,
    /// Whether a sync has read the value since the app started.
    pub read: bool,
    /// Whether the vault holds an account's data, signed in or not.
    pub held: bool,
}

pub fn get(conn: &Connection) -> AppResult<Retention> {
    let held = crate::spaces::vault_collection(conn)?.is_some();
    Ok(conn.query_row(
        "SELECT days, pick, read_at IS NOT NULL FROM trash_retention",
        [],
        |r| {
            Ok(Retention {
                days: r.get(0)?,
                pick: r.get(1)?,
                read: r.get(2)?,
                held,
            })
        },
    )?)
}

fn keeps_longer(a: u32, b: u32) -> bool {
    a != b && (a == 0 || (b != 0 && a > b))
}

/// Take the setting this device had before it knew the account's value.
/// `own` is `None` when the user never chose one. It counts once per
/// sign-in, and the longer value stays. The value an account left behind in
/// the setting is no choice.
pub fn settle(conn: &Connection, own: Option<u32>, signed_in: bool) -> AppResult<Retention> {
    if !signed_in {
        signed_out(conn)?;
    }
    let days = get(conn)?.days;
    let had: Option<u32> = conn.query_row("SELECT had FROM trash_retention", [], |r| r.get(0))?;
    let pick =
        own.filter(|own| Some(*own) != had && days.is_none_or(|days| keeps_longer(*own, days)));
    conn.execute(
        "UPDATE trash_retention SET pick = ?1, offered = ?2 WHERE offered = 0",
        params![pick, signed_in],
    )?;
    get(conn)
}

/// The user chose `days` for the account, looking at `shown`, which is `None`
/// where the account had no value. A sync may have read another one since:
/// then the longer stays. The pick is written down even when it is the
/// account's value, as a sync may be sending the one before it.
pub fn choose(conn: &Connection, days: u32, shown: Option<u32>) -> AppResult<Retention> {
    let known = get(conn)?;
    let stands = match known.pick.or(known.days) {
        Some(now) => shown == Some(now) || keeps_longer(days, now),
        None => true,
    };
    if stands {
        conn.execute(
            "UPDATE trash_retention SET pick = ?1, offered = 1",
            params![days],
        )?;
    }
    get(conn)
}

/// How old trash may get before a sweep takes it now, `None` to keep all of
/// it. `own` is the device's setting, which counts in a vault that never had
/// an account. Without a session, one that did keeps its trash: what goes here
/// would go from the account at the next sign-in.
pub fn in_force(conn: &Connection, own: u32, signed_in: bool) -> AppResult<Option<u32>> {
    let days = if signed_in {
        let now = now_ms();
        conn.query_row(
            "SELECT CASE WHEN offered AND pick IS NULL AND read_at > ?1 AND read_at <= ?2
                         THEN days END
               FROM trash_retention",
            params![now - READ_LASTS_MS, now],
            |r| r.get(0),
        )?
    } else if get(conn)?.held {
        None
    } else {
        Some(own)
    };
    Ok(days.filter(|days| *days > 0))
}

/// What the device that makes an account's vault writes. `None` leaves the
/// question open: this device holds trash the default would delete, and
/// nobody has agreed to that.
pub fn for_new_vault(conn: &Connection) -> AppResult<Option<u32>> {
    let known = get(conn)?;
    if let Some(days) = known.pick.or(known.days) {
        return Ok(Some(days));
    }
    let old = crate::trash::expired_counts(conn, DEFAULT_DAYS)?;
    Ok((old.notes == 0 && old.folders == 0).then_some(DEFAULT_DAYS))
}

/// A sync found `account` on the server. Returns what it should write there.
/// A pick made on top of another device's change stays only if it keeps
/// trash longer.
pub fn found(conn: &Connection, account: Option<u32>) -> AppResult<Option<u32>> {
    let known = get(conn)?;
    let pick = known.pick.filter(|pick| match account {
        Some(days) if known.days == account => *pick != days,
        Some(days) => keeps_longer(*pick, days),
        None => true,
    });
    if (known.days, known.pick) != (account, pick) {
        conn.execute(
            "UPDATE trash_retention SET days = ?1, pick = ?2",
            params![account, pick],
        )?;
    }
    Ok(pick)
}

/// The server took `days`. A later pick waits for the next sync.
pub fn written(conn: &Connection, days: u32) -> AppResult<()> {
    conn.execute(
        "UPDATE trash_retention SET days = ?1, pick = NULLIF(pick, ?1)",
        params![days],
    )?;
    Ok(())
}

/// A sync that knows the account's value went through at `now`, by this
/// device's clock. Rewritten only now and then, as every write costs a flush.
pub fn confirm(conn: &Connection, now: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE trash_retention SET read_at = ?1
          WHERE read_at IS NULL OR read_at NOT BETWEEN ?1 - ?2 AND ?1",
        params![now, READ_LASTS_MS / 6],
    )?;
    Ok(())
}

/// A sync went through at `at`. Another one may correct it in both
/// directions, so a time from a wrong clock does not stay. Like
/// [`confirm`], written only now and then.
pub fn synced(conn: &Connection, at: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE trash_retention SET synced_at = ?1
          WHERE synced_at IS NULL OR synced_at NOT BETWEEN ?1 - ?2 AND ?1",
        params![at, READ_LASTS_MS],
    )?;
    Ok(())
}

/// No sync stands by the value: the app starts, or the record cannot be read.
pub fn forget_reading(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "UPDATE trash_retention SET read_at = NULL WHERE read_at IS NOT NULL",
        [],
    )?;
    Ok(())
}

/// The session ended. What the user sets from here on is offered to the
/// next one, see [`settle`], whose first sync has to be told of the vault
/// again to learn the value.
pub fn signed_out(conn: &Connection) -> AppResult<()> {
    let left = conn.execute(
        "UPDATE trash_retention SET had = COALESCE(days, had), days = NULL, read_at = NULL,
                offered = 0
          WHERE offered = 1 OR days IS NOT NULL OR read_at IS NOT NULL",
        [],
    )?;
    if left > 0 {
        conn.execute("UPDATE account SET stoken = NULL", [])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        conn
    }

    /// The user changes what the setting shows.
    fn pick(conn: &Connection, days: u32) {
        let known = get(conn).unwrap();
        choose(conn, days, known.pick.or(known.days)).unwrap();
    }

    /// A device whose last sync read `days`.
    fn synced(days: Option<u32>) -> Connection {
        let conn = db();
        settle(&conn, None, true).unwrap();
        assert_eq!(found(&conn, days).unwrap(), None);
        confirm(&conn, now_ms()).unwrap();
        conn
    }

    #[test]
    fn signed_in_a_sweep_waits_for_a_sync_to_read_the_accounts_value() {
        let conn = synced(Some(90));
        assert_eq!(in_force(&conn, 30, true).unwrap(), Some(90));
        assert_eq!(in_force(&conn, 30, false).unwrap(), Some(30));

        forget_reading(&conn).unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), None);
        confirm(&conn, now_ms()).unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), Some(90));

        // Offline since: another device may have changed it.
        conn.execute(
            "UPDATE trash_retention SET read_at = read_at - ?1",
            [READ_LASTS_MS],
        )
        .unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), None);
        confirm(&conn, now_ms()).unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), Some(90));

        // The clock was ahead at that sync.
        conn.execute("UPDATE trash_retention SET read_at = read_at + 60000", [])
            .unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), None);
        confirm(&conn, now_ms()).unwrap();

        // A change of this device's that no sync has written.
        pick(&conn, 7);
        assert_eq!(in_force(&conn, 30, true).unwrap(), None);
        written(&conn, 7).unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), Some(7));

        for keeps in [None, Some(0)] {
            assert_eq!(in_force(&synced(keeps), 30, true).unwrap(), None);
        }

        // The device's own setting has not been heard yet.
        let conn = db();
        found(&conn, Some(30)).unwrap();
        confirm(&conn, now_ms()).unwrap();
        assert_eq!(in_force(&conn, 90, true).unwrap(), None);
    }

    #[test]
    fn signed_out_the_setting_counts_and_only_a_change_of_it_is_offered() {
        for (own, account, sent) in [
            // Shorter by another device's choice meanwhile.
            (90, 7, None),
            (30, 7, Some(30)),
            (30, 90, None),
            (0, 90, Some(0)),
        ] {
            // The session ended with its browser tab, and nothing said so.
            let conn = synced(Some(90));
            settle(&conn, Some(90), false).unwrap();
            settle(&conn, Some(own), false).unwrap();
            let expected = (own > 0).then_some(own);
            assert_eq!(in_force(&conn, own, false).unwrap(), expected);
            assert_eq!(settle(&conn, Some(own), true).unwrap().days, None);
            assert_eq!(
                found(&conn, Some(account)).unwrap(),
                sent,
                "{own} {account}"
            );
        }

        // Over before the setting was handed over, in an account without a value.
        let conn = db();
        confirm(&conn, now_ms()).unwrap();
        signed_out(&conn).unwrap();
        assert!(!settle(&conn, None, true).unwrap().read);

        let conn = synced(Some(90));
        signed_out(&conn).unwrap();
        settle(&conn, Some(7), true).unwrap();
        crate::sync_items::forget_account(&conn).unwrap();
        assert_eq!(for_new_vault(&conn).unwrap(), Some(7), "another account");
    }

    #[test]
    fn a_vault_with_an_account_keeps_its_trash_while_there_is_no_session() {
        let conn = synced(Some(30));
        conn.execute(
            "UPDATE spaces SET collection_uid = 'c' WHERE id = 'vault'",
            [],
        )
        .unwrap();
        assert_eq!(in_force(&conn, 7, true).unwrap(), Some(30));
        assert!(settle(&conn, Some(7), false).unwrap().held);
        assert_eq!(in_force(&conn, 7, false).unwrap(), None);

        settle(&conn, Some(7), true).unwrap();
        found(&conn, Some(30)).unwrap();
        confirm(&conn, now_ms()).unwrap();
        assert_eq!(in_force(&conn, 7, true).unwrap(), Some(30));
    }

    #[test]
    fn the_setting_a_device_signs_in_with_counts_once_and_the_longer_stays() {
        for (own, account, sent) in [
            (None, None, None),
            (None, Some(30), None),
            (Some(7), None, Some(7)),
            (Some(7), Some(30), None),
            (Some(30), Some(30), None),
            (Some(90), Some(30), Some(90)),
            (Some(0), Some(90), Some(0)),
            (Some(90), Some(0), None),
        ] {
            // Handed over before the first sync, and after it.
            let conn = db();
            settle(&conn, own, false).unwrap();
            settle(&conn, own, true).unwrap();
            assert_eq!(found(&conn, account).unwrap(), sent, "{own:?} {account:?}");
            let conn = db();
            found(&conn, account).unwrap();
            settle(&conn, own, true).unwrap();
            assert_eq!(found(&conn, account).unwrap(), sent, "{own:?} {account:?}");

            // Shorter by someone's choice since then.
            if let Some(days) = sent {
                written(&conn, days).unwrap();
            }
            found(&conn, Some(1)).unwrap();
            assert_eq!(settle(&conn, own, true).unwrap().pick, None);
        }
    }

    #[test]
    fn a_change_wins_unless_another_device_changed_the_value_meanwhile() {
        let conn = synced(Some(30));
        pick(&conn, 7);
        assert_eq!(found(&conn, Some(30)).unwrap(), Some(7));
        assert_eq!(found(&conn, Some(90)).unwrap(), None);
        assert_eq!(get(&conn).unwrap().days, Some(90));

        pick(&conn, 0);
        assert_eq!(found(&conn, Some(7)).unwrap(), Some(0));
        // Refused by the server, and read again.
        assert_eq!(found(&conn, Some(7)).unwrap(), Some(0));
        written(&conn, 0).unwrap();
        assert_eq!(get(&conn).unwrap().pick, None);

        // Picked again while the first pick was on its way.
        pick(&conn, 7);
        pick(&conn, 90);
        written(&conn, 7).unwrap();
        assert_eq!(get(&conn).unwrap().pick, Some(90));

        // A sync read another value than the one the user was looking at.
        for (days, shown, sent) in [(7, Some(30), None), (30, None, None), (0, None, Some(0))] {
            let conn = synced(Some(90));
            choose(&conn, days, shown).unwrap();
            assert_eq!(found(&conn, Some(90)).unwrap(), sent, "{days} {shown:?}");
        }

        // Taken back while it was on its way.
        let conn = synced(Some(0));
        pick(&conn, 7);
        pick(&conn, 0);
        written(&conn, 7).unwrap();
        assert_eq!(found(&conn, Some(7)).unwrap(), Some(0));
    }

    #[test]
    fn trash_counts_from_the_last_sync_when_the_clock_is_behind_it() {
        const DAY_MS: i64 = 24 * 60 * 60 * 1000;
        let conn = synced(Some(30));
        let last_sync = now_ms() - DAY_MS;
        super::synced(&conn, last_sync).unwrap();
        // It outlasts the session and the run of the app.
        signed_out(&conn).unwrap();
        crate::sync_items::forget_account(&conn).unwrap();
        forget_reading(&conn).unwrap();

        conn.execute_batch(
            "INSERT INTO collections (id, name, created, modified) VALUES ('f', 'F', 1, 1);
             INSERT INTO notes (id, created, modified) VALUES ('n', 1, 1), ('later', 1, 1);",
        )
        .unwrap();
        let trashed = |table: &str, id: &str, now: i64| -> i64 {
            crate::tree_batch::trash_row(&conn, table, id, now).unwrap();
            let sql = format!("SELECT trashed_at FROM {table} WHERE id = ?1");
            conn.query_row(&sql, [id], |r| r.get(0)).unwrap()
        };
        let behind = last_sync - 60 * DAY_MS;
        assert_eq!(trashed("notes", "n", behind), last_sync);
        assert_eq!(trashed("collections", "f", behind), last_sync);
        assert_eq!(trashed("notes", "later", last_sync + 1), last_sync + 1);
        assert_eq!(trashed("notes", "n", now_ms()), last_sync, "it stays");
    }

    #[test]
    fn a_new_vault_gets_the_default_unless_that_would_delete_something_unasked() {
        let mut conn = db();
        assert_eq!(for_new_vault(&conn).unwrap(), Some(DEFAULT_DAYS));
        conn.execute(
            "INSERT INTO notes (id, created, modified, trashed_at) VALUES ('n', 1, 1, 1)",
            [],
        )
        .unwrap();
        assert_eq!(for_new_vault(&conn).unwrap(), None);
        settle(&conn, Some(7), false).unwrap();
        assert_eq!(for_new_vault(&conn).unwrap(), Some(7));
        assert_eq!(crate::trash::sweep(&mut conn, 7, true).unwrap(), None);
        assert_eq!(crate::trash::sweep(&mut conn, 7, false).unwrap(), Some(1));
    }

    #[test]
    fn another_account_is_offered_what_held_here() {
        let conn = synced(Some(0));
        crate::sync_items::forget_account(&conn).unwrap();
        assert_eq!(in_force(&conn, 30, true).unwrap(), None);
        assert_eq!(found(&conn, Some(30)).unwrap(), Some(0));
    }
}
