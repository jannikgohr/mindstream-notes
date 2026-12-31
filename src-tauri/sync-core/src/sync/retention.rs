//! How long the account keeps its trash, in the content of the vault's own
//! record on the server: a JSON object with `trash_days`, zero for forever.
//! Apps before 0.5.2 leave the record alone. A field this app does not know
//! goes back up as it came.
//!
//! What a device does with the value is in `trash_retention`.

use mindstream_storage_core::trash_retention;
use serde_json::{Map, Value};

use super::*;

const TRASH_DAYS: &str = "trash_days";

const MOST_OFF_MS: i64 = 24 * 60 * 60 * 1000;

type Record = Map<String, Value>;

/// What a sync knows of the account's value.
#[derive(Default)]
pub(super) enum Visit {
    /// The vault did not change, so neither did the value.
    #[default]
    Unchanged,
    /// The vault's record cannot be read, or not by this app.
    Unread,
    Read,
    /// Read, and this device has another value to write.
    Pick(Box<Collection>, Record, u32),
}

fn parse(content: &[u8]) -> AppResult<(Record, Option<u32>)> {
    if content.is_empty() {
        return Ok((Record::new(), None));
    }
    let unreadable = |what: &dyn std::fmt::Display| {
        AppError::InvalidArg(format!("the vault's record is not as expected: {what}"))
    };
    let record: Record = serde_json::from_slice(content).map_err(|e| unreadable(&e))?;
    let days = match record.get(TRASH_DAYS) {
        None | Some(Value::Null) => None,
        Some(days) => Some(
            days.as_u64()
                .and_then(|days| u32::try_from(days).ok())
                .ok_or_else(|| unreadable(days))?,
        ),
    };
    Ok((record, days))
}

fn content(mut record: Record, days: u32) -> Vec<u8> {
    record.insert(TRASH_DAYS.into(), days.into());
    Value::Object(record).to_string().into_bytes()
}

/// The record of a vault this device makes.
pub(super) fn new_record(db: &Db) -> AppResult<Vec<u8>> {
    Ok(db
        .with_conn(trash_retention::for_new_vault)?
        .map(|days| content(Record::new(), days))
        .unwrap_or_default())
}

/// Nothing may go by the value read before, also when the rest of the sync
/// fails.
pub(super) fn unread(db: &Db) -> AppResult<Visit> {
    db.with_conn(trash_retention::forget_reading)?;
    Ok(Visit::Unread)
}

pub(super) fn read(db: &Db, vault: Collection) -> AppResult<Visit> {
    let read = vault
        .content()
        .map_err(|e| AppError::InvalidArg(format!("the vault's record: {e}")))
        .and_then(|content| parse(&content));
    let (record, days) = match read {
        Ok(read) => read,
        Err(err) => {
            log::warn!("[sync] trash is kept, as how long is not known: {err}");
            return unread(db);
        }
    };
    Ok(match db.with_conn(|c| trash_retention::found(c, days))? {
        Some(pick) => Visit::Pick(Box::new(vault), record, pick),
        None => Visit::Read,
    })
}

impl Visit {
    /// Write this device's pick, which may be another by now. The server
    /// refuses it when another device wrote the record since it was read, and
    /// the next sync looks again. The rest of the sync does not wait on this,
    /// so a failure is only logged.
    #[maybe_async::maybe_async]
    pub(super) async fn write(self, db: &Db, cm: &CollectionManager) -> AppResult<Self> {
        let Visit::Pick(mut vault, record, days) = self else {
            return Ok(self);
        };
        let days = db.with_conn(trash_retention::get)?.pick.unwrap_or(days);
        #[cfg(test)]
        super::tests::committing();
        let sent = match vault.set_content(&content(record, days)) {
            Ok(()) => cm.transaction(&vault, None).await,
            Err(err) => Err(err),
        };
        if let Err(err) = sent {
            log::warn!("[sync] how long to keep trash is not written yet: {err}");
            return Ok(Visit::Unread);
        }
        db.with_conn(|c| trash_retention::written(c, days))?;
        Ok(Visit::Read)
    }

    /// The sync went through. If it was `whole`, what it knows of the value
    /// may be acted on, unless this device cannot tell how old its trash is.
    pub(super) fn confirm(&self, db: &Db, server_date: Option<&str>, whole: bool) -> AppResult<()> {
        let now = mindstream_storage_core::time::now_ms();
        let server = server_date.and_then(server_time);
        let clock_is_off = server.is_some_and(|server| (now - server).abs() > MOST_OFF_MS);
        if clock_is_off {
            log::warn!("[sync] trash is kept, as this device's clock is not the server's");
        }
        let stands = whole && !matches!(self, Visit::Unread);
        db.with_conn_mut(|c| {
            let tx = c.transaction()?;
            trash_retention::synced(&tx, server.unwrap_or(now))?;
            if clock_is_off {
                trash_retention::forget_reading(&tx)?;
            } else if stands {
                trash_retention::confirm(&tx, now)?;
            }
            Ok(tx.commit()?)
        })
    }
}

/// The time in the `Date` header of an answer, if it can be read.
fn server_time(date: &str) -> Option<i64> {
    let date = chrono::DateTime::parse_from_rfc2822(date).ok()?;
    wire_time(date.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use mindstream_storage_core::db::open_memory_for_tests;
    use mindstream_storage_core::time::now_ms;

    use super::*;

    fn synced_at(db: &Db) -> Option<i64> {
        db.with_conn(
            |c| Ok(c.query_row("SELECT synced_at FROM trash_retention", [], |r| r.get(0))?),
        )
        .unwrap()
    }

    /// The header of an answer sent `off` milliseconds from now.
    fn date(off: i64) -> String {
        chrono::DateTime::from_timestamp_millis(now_ms() + off)
            .unwrap()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string()
    }

    #[test]
    fn a_clock_more_than_a_day_from_the_servers_does_not_confirm() {
        const MINUTE: i64 = 60_000;
        for (server, confirms) in [
            (Some(date(0)), true),
            (Some(date(MOST_OFF_MS - MINUTE)), true),
            (Some(date(MINUTE - MOST_OFF_MS)), true),
            (Some(date(MOST_OFF_MS + MINUTE)), false),
            (Some(date(-MOST_OFF_MS - MINUTE)), false),
            (None, true),
            (Some("yesterday".into()), true),
            (Some("Sun, 06 Nov 1904 08:49:37 GMT".into()), true),
        ] {
            let db = open_memory_for_tests();
            Visit::Read.confirm(&db, server.as_deref(), true).unwrap();
            let read = db.with_conn(trash_retention::get).unwrap().read;
            assert_eq!(read, confirms, "{server:?}");
        }
        // A sync that answered without the header stood by the value before.
        let db = open_memory_for_tests();
        for (server, confirms) in [
            (None, true),
            (Some(date(-2 * MOST_OFF_MS)), false),
            (Some(date(0)), true),
        ] {
            Visit::Read.confirm(&db, server.as_deref(), true).unwrap();
            let read = db.with_conn(trash_retention::get).unwrap().read;
            assert_eq!(read, confirms, "{server:?}");
        }
        let db = open_memory_for_tests();
        Visit::Read.confirm(&db, None, false).unwrap();
        assert!(!db.with_conn(trash_retention::get).unwrap().read);
        assert!(synced_at(&db).is_some());
    }

    #[test]
    fn the_time_of_the_last_sync_follows_the_server_in_both_directions() {
        const DAY: i64 = 86_400_000;
        let db = open_memory_for_tests();
        let sync = |server: Option<i64>| {
            let server = server.map(date);
            Visit::Unchanged
                .confirm(&db, server.as_deref(), true)
                .unwrap();
            // The header is to the second.
            (synced_at(&db).unwrap() - now_ms() + 30_000).div_euclid(DAY)
        };
        // The device's own clock, then the server's: behind it and ahead.
        assert_eq!(sync(None), 0);
        assert_eq!(sync(Some(-60 * DAY)), -60);
        assert_eq!(sync(Some(60 * DAY)), 60);
        assert_eq!(sync(None), 0);
    }
}
