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

    /// The sync went through, so what it knows of the value may be acted on,
    /// if this device can tell how old its trash is.
    pub(super) fn confirm(&self, db: &Db, server_date: Option<&str>) -> AppResult<()> {
        let now = mindstream_storage_core::time::now_ms();
        match self {
            Visit::Unread => Ok(()),
            _ if clock_is_off(now, server_date) => {
                log::warn!("[sync] trash is kept, as this device's clock is not the server's");
                Ok(db.with_conn(trash_retention::forget_reading)?)
            }
            _ => Ok(db.with_conn(trash_retention::confirm)?),
        }
    }
}

/// Whether `now` is more than a day from the `Date` header of an answer.
/// Without a header that can be read the clock is taken as it is.
fn clock_is_off(now: i64, server_date: Option<&str>) -> bool {
    server_date
        .and_then(|date| chrono::DateTime::parse_from_rfc2822(date).ok())
        .is_some_and(|date| (now - date.timestamp_millis()).abs() > MOST_OFF_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_more_than_a_day_from_the_servers_is_off() {
        let date = Some("Sun, 06 Nov 1994 08:49:37 GMT");
        let now = 784_111_777_000;
        for (off, is_off) in [
            (0, false),
            (MOST_OFF_MS, false),
            (-MOST_OFF_MS, false),
            (MOST_OFF_MS + 1, true),
            (-MOST_OFF_MS - 1, true),
        ] {
            assert_eq!(clock_is_off(now + off, date), is_off, "{off}");
        }
        for unknown in [None, Some(""), Some("yesterday")] {
            assert!(!clock_is_off(0, unknown), "{unknown:?}");
        }
    }
}
