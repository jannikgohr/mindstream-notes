//! Hearing of a change that a sync has to send, from the one place every
//! writer passes: the rows themselves.

use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;

use crate::error::AppResult;

/// Call `changed` whenever `conn` leaves a row, a delete or a setting to be
/// sent that was not there before. A sync that stores what it pulled, or
/// that its push was taken, does not count.
///
/// It hears of a write before its transaction commits, also of one that is
/// rolled back. Another connection to the same database, such as a notes
/// import's, is not heard.
pub fn watch(conn: &Connection, changed: impl Fn() + Send + 'static) -> AppResult<()> {
    conn.create_scalar_function(c"unsent_change", 0, FunctionFlags::SQLITE_UTF8, move |_| {
        changed();
        Ok(None::<i64>)
    })?;
    let mut triggers = String::new();
    for table in ["notes", "collections", "assets", "signatures", "favourites"] {
        triggers.push_str(&format!(
            "CREATE TEMP TRIGGER unsent_{table}_insert AFTER INSERT ON main.{table}
              WHEN new.rev > new.pushed_rev
             BEGIN SELECT unsent_change(); END;
             CREATE TEMP TRIGGER unsent_{table}_update AFTER UPDATE OF rev ON main.{table}
              WHEN new.rev > old.rev AND new.rev > new.pushed_rev
             BEGIN SELECT unsent_change(); END;"
        ));
    }
    conn.execute_batch(&format!(
        "{triggers}
         CREATE TEMP TRIGGER unsent_delete AFTER UPDATE OF state ON main.sync_items
          WHEN new.state = 'retiring' AND old.state != 'retiring'
         BEGIN SELECT unsent_change(); END;
         CREATE TEMP TRIGGER unsent_trash_retention AFTER UPDATE OF pick ON main.trash_retention
          WHEN new.pick IS NOT NULL
         BEGIN SELECT unsent_change(); END;"
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::notes::{CreateNote, UpdateNote};
    use crate::sync_items::{self, SYNCED};
    use crate::{collections, favourites, notes, trash_retention, tree_batch};

    #[test]
    fn a_change_to_send_is_heard_and_nothing_else() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&mut conn).unwrap();
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        watch(&conn, move || {
            count.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
        let heard = || heard.swap(0, Ordering::Relaxed) > 0;

        let folder = collections::create(
            &conn,
            serde_json::from_value(serde_json::json!({ "name": "Folder" })).unwrap(),
        )
        .unwrap()
        .id;
        assert!(heard(), "a new folder");
        let id = notes::create(
            &conn,
            serde_json::from_value::<CreateNote>(serde_json::json!({ "title": "Note" })).unwrap(),
        )
        .unwrap()
        .summary
        .id;
        assert!(heard(), "a new note");
        let save = |conn: &mut Connection, change: serde_json::Value| {
            let mut input = serde_json::json!({ "id": id });
            input
                .as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            notes::update(conn, serde_json::from_value::<UpdateNote>(input).unwrap()).unwrap();
        };
        save(&mut conn, serde_json::json!({ "body": "typed" }));
        assert!(heard(), "an edit");
        save(&mut conn, serde_json::json!({ "title": "Renamed" }));
        assert!(heard(), "a rename");
        let item = || vec![tree_batch::TreeItemRef::Note { id: id.clone() }];
        tree_batch::move_many_items(&mut conn, item(), Some(folder)).unwrap();
        assert!(heard(), "a move");
        favourites::set(&conn, &id, true).unwrap();
        assert!(heard(), "a favourite");

        // What a sync writes: a push that was taken, and a pulled revision.
        let sent = format!("UPDATE notes SET {SYNCED} WHERE id = ?1");
        conn.execute(&sent, [&id]).unwrap();
        sync_items::live_for_tests(&conn, "notes", &id, "uid", "etag");
        conn.execute(
            &format!("UPDATE notes SET body = 'pulled', {SYNCED} WHERE id = ?1"),
            [&id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO notes (id, title, body, position, created, modified, rev, pushed_rev)
             VALUES ('pulled', 'P', '', 0, 1, 1, 1, 1)",
            [],
        )
        .unwrap();
        assert!(!heard(), "what a sync stores");

        // Kept on this device alone.
        crate::pdf_text::store_text(&conn, &id, "page").unwrap();
        assert!(!heard(), "what is not synced");

        tree_batch::trash_many_items(&mut conn, item()).unwrap();
        assert!(heard(), "a trash");
        conn.execute(&sent, [&id]).unwrap();
        tree_batch::purge_many_items(&mut conn, item()).unwrap();
        assert!(heard(), "a delete for good");
        trash_retention::choose(&conn, 7, None).unwrap();
        assert!(heard(), "how long the account keeps trash");
    }
}
