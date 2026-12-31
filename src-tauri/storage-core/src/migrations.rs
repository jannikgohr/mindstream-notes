//! The schema.
//!
//! `MIGRATIONS` is ordered by target version. `run` reads `PRAGMA
//! user_version` and applies every entry above it, one transaction each. To
//! change the schema after a release, append an entry; never edit a shipped
//! one.

use rusqlite::Connection;

use crate::error::{AppError, AppResult};

/// Marks a file as a Mindstream database of this lineage ("MSNB"). A file
/// without it predates the baseline and is never opened as a current one.
pub const APPLICATION_ID: i32 = 0x4D53_4E42;

/// Why `run` refused a database, for a caller to tell the two apart.
pub const REASON_DATABASE_OBSOLETE: &str = "database_obsolete";
pub const REASON_DATABASE_NEWER: &str = "database_newer";

struct Migration {
    to: u32,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        to: 1,
        // Every time is integer milliseconds since the Unix epoch.
        //
        // Sync columns, on each synced table: `rev` and `pushed_rev` say whether
        // the row has changes to push, see the triggers below. Its server item is
        // in `sync_items`. `space_id` names the space a row belongs to (`spaces`)
        // and so the collection it syncs with.
        //
        // A note or folder also carries the order of its moves (`moved_at`,
        // `carry_gen`, `carry_depth`, `carried_at`, see `moves`) and its `claim`:
        // `home` in its space, `awaiting` the item another space has for it, or
        // `grace` while an item of a space this device cannot see may still
        // continue the move. `from_*` is the item it was let go from and
        // `awaits_*` the item it waits for, by collection uid; `waited` counts
        // the syncs it has waited (`sync::claim`).
        //
        // `trashed_at` on a note or folder puts it in the trash where it is.
        // What is in a trashed folder is in the trash with it and keeps its own
        // `trashed_at`, so restoring the folder brings back only what it hid.
        sql: r#"
        -- One row per space this device knows: the vault, always there, and
        -- each shared folder, whose id is its collection's uid. The vault's
        -- `collection_uid` is NULL until the device has found or made it.
        -- `stoken` is the space's pull cursor and `holds` counts the syncs it
        -- has held back for items it could not apply yet (`sync::pull`).
        -- `role`, `owner` and `shared_by_me` say what this account is in a
        -- shared folder. `passed_over` is a JSON list of the item types its
        -- pulls met and this version does not know (`sync::later_kinds`).
        -- A space goes only once its rows have: nothing cascades from here.
        CREATE TABLE spaces (
            id             TEXT PRIMARY KEY,
            kind           TEXT NOT NULL CHECK (kind IN ('vault', 'shared')),
            collection_uid TEXT UNIQUE,
            stoken         TEXT,
            holds          INTEGER NOT NULL DEFAULT 0 CHECK (holds >= 0),
            role           TEXT CHECK (role IN ('read_only', 'read_write', 'admin')),
            owner          TEXT,
            shared_by_me   INTEGER NOT NULL DEFAULT 0 CHECK (shared_by_me IN (0, 1)),
            passed_over    TEXT,
            CHECK ((kind = 'vault') = (id = 'vault')),
            CHECK (kind = 'vault' OR collection_uid = id),
            CHECK (kind = 'shared' OR (role IS NULL AND owner IS NULL AND shared_by_me = 0))
        ) STRICT;
        INSERT INTO spaces (id, kind) VALUES ('vault', 'vault');

        -- The account this database syncs with, and its cursor over the
        -- account's collections (`sync::changes`). A sign-out clears the
        -- cursor and keeps who it was.
        CREATE TABLE account (
            id         INTEGER PRIMARY KEY CHECK (id = 1),
            server_url TEXT NOT NULL,
            username   TEXT NOT NULL,
            stoken     TEXT
        ) STRICT;

        -- `anchor` marks the top folder of a shared folder's space.
        CREATE TABLE collections (
            id                   TEXT PRIMARY KEY,
            parent_collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
            name                 TEXT NOT NULL,
            position             INTEGER NOT NULL DEFAULT 0,
            created              INTEGER NOT NULL CHECK (created > 0),
            modified             INTEGER NOT NULL CHECK (modified > 0),
            trashed_at           INTEGER CHECK (trashed_at > 0),
            rev                  INTEGER NOT NULL DEFAULT 1 CHECK (rev > 0),
            pushed_rev           INTEGER NOT NULL DEFAULT 0
                                 CHECK (pushed_rev >= 0 AND pushed_rev <= rev),
            claim                TEXT NOT NULL DEFAULT 'home'
                                 CHECK (claim IN ('home', 'awaiting', 'grace')),
            waited               INTEGER NOT NULL DEFAULT 0 CHECK (waited >= 0),
            from_space           TEXT,
            from_uid             TEXT,
            awaits_space         TEXT,
            awaits_uid           TEXT,
            moved_at             INTEGER NOT NULL DEFAULT 0 CHECK (moved_at >= 0),
            carry_gen            INTEGER NOT NULL DEFAULT 0 CHECK (carry_gen >= 0),
            carry_depth          INTEGER NOT NULL DEFAULT 0 CHECK (carry_depth >= 0),
            carried_at           INTEGER NOT NULL DEFAULT 0 CHECK (carried_at >= 0),
            space_id             TEXT NOT NULL DEFAULT 'vault' REFERENCES spaces(id),
            anchor               INTEGER NOT NULL DEFAULT 0 CHECK (anchor IN (0, 1)),
            unknown_fields       BLOB,
            CHECK (anchor = 0 OR space_id != 'vault')
        ) STRICT;
        CREATE INDEX idx_collections_parent ON collections(parent_collection_id);
        CREATE INDEX idx_collections_trashed ON collections(trashed_at);
        CREATE INDEX idx_collections_unpushed ON collections(space_id) WHERE rev > pushed_rev;
        CREATE INDEX idx_collections_space ON collections(space_id);
        CREATE UNIQUE INDEX idx_collections_anchor ON collections(space_id) WHERE anchor = 1;

        -- `note_kind` has no CHECK: plugins add kinds. It also names the
        -- shape of `yrs_state`: the editor's y-prosemirror fragment for
        -- Markdown, a Y.Text "body" for plugin documents, and its own editor's
        -- document for every other kind.
        -- `pdf_text` is derived on each device and never synced: NULL is not
        -- yet extracted, '' extracted and empty.
        -- `tags_state` is the mergeable source of `note_tags`.
        -- `plugin_data_state` is what plugins keep on the note (`plugin_data`),
        -- NULL for nothing. Writing it changes no `modified` or `change_seq`.
        -- `change_seq` and `changed_at` are set by trigger on every content
        -- write, so that no write path, sync included, can skip them.
        CREATE TABLE notes (
            id                   TEXT PRIMARY KEY,
            parent_collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
            title                TEXT NOT NULL DEFAULT 'Untitled',
            body                 TEXT NOT NULL DEFAULT '',
            position             INTEGER NOT NULL DEFAULT 0,
            created              INTEGER NOT NULL CHECK (created > 0),
            modified             INTEGER NOT NULL CHECK (modified > 0),
            trashed_at           INTEGER CHECK (trashed_at > 0),
            note_kind            TEXT NOT NULL DEFAULT 'markdown',
            yrs_state            BLOB,
            tags_state           BLOB,
            plugin_data_state    BLOB,
            pdf_text             TEXT,
            pdf_text_signature   TEXT,
            rev                  INTEGER NOT NULL DEFAULT 1 CHECK (rev > 0),
            pushed_rev           INTEGER NOT NULL DEFAULT 0
                                 CHECK (pushed_rev >= 0 AND pushed_rev <= rev),
            claim                TEXT NOT NULL DEFAULT 'home'
                                 CHECK (claim IN ('home', 'awaiting', 'grace')),
            waited               INTEGER NOT NULL DEFAULT 0 CHECK (waited >= 0),
            from_space           TEXT,
            from_uid             TEXT,
            awaits_space         TEXT,
            awaits_uid           TEXT,
            moved_at             INTEGER NOT NULL DEFAULT 0 CHECK (moved_at >= 0),
            carry_gen            INTEGER NOT NULL DEFAULT 0 CHECK (carry_gen >= 0),
            carry_depth          INTEGER NOT NULL DEFAULT 0 CHECK (carry_depth >= 0),
            carried_at           INTEGER NOT NULL DEFAULT 0 CHECK (carried_at >= 0),
            space_id             TEXT NOT NULL DEFAULT 'vault' REFERENCES spaces(id),
            change_seq           INTEGER NOT NULL DEFAULT 0,
            changed_at           INTEGER NOT NULL DEFAULT 0 CHECK (changed_at >= 0),
            unknown_fields       BLOB
        ) STRICT;
        CREATE INDEX idx_notes_trashed ON notes(trashed_at);
        CREATE INDEX idx_notes_unpushed ON notes(space_id) WHERE rev > pushed_rev;
        CREATE INDEX idx_notes_space ON notes(space_id);
        CREATE INDEX idx_notes_change_seq ON notes(change_seq, note_kind);
        -- Every column a note summary reads, in listing order. Without it,
        -- listing the tree walks each note's body and CRDT state.
        CREATE INDEX idx_notes_summary ON notes(
            parent_collection_id, position, title, id, created, modified,
            trashed_at, note_kind
        );

        CREATE TABLE note_tags (
            note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            tag     TEXT NOT NULL,
            PRIMARY KEY (note_id, tag)
        ) STRICT;

        CREATE VIEW active_notes AS
        WITH RECURSIVE trashed_folders(id) AS (
            SELECT id FROM collections WHERE trashed_at IS NOT NULL
            UNION
            SELECT c.id FROM collections c JOIN trashed_folders t ON c.parent_collection_id = t.id
        )
        SELECT n.* FROM notes n
        WHERE n.trashed_at IS NULL
          AND NOT EXISTS (SELECT 1 FROM trashed_folders t WHERE t.id = n.parent_collection_id);

        -- The number comes from a counter rather than the highest row, which
        -- a purge would lower and so hand out again.
        CREATE TABLE note_change_counter (value INTEGER NOT NULL) STRICT;
        INSERT INTO note_change_counter(value) VALUES (0);
        CREATE TRIGGER note_changed_insert AFTER INSERT ON notes BEGIN
            UPDATE note_change_counter SET value = value + 1;
            UPDATE notes SET
                change_seq = (SELECT value FROM note_change_counter),
                changed_at = CAST(ROUND(unixepoch('subsec') * 1000) AS INTEGER)
            WHERE id = new.id;
        END;
        CREATE TRIGGER note_changed_update AFTER UPDATE OF title, body, yrs_state, note_kind ON notes
            WHEN old.title IS NOT new.title
              OR old.body IS NOT new.body
              OR old.yrs_state IS NOT new.yrs_state
              OR old.note_kind IS NOT new.note_kind
        BEGIN
            UPDATE note_change_counter SET value = value + 1;
            UPDATE notes SET
                change_seq = (SELECT value FROM note_change_counter),
                changed_at = CAST(ROUND(unixepoch('subsec') * 1000) AS INTEGER)
            WHERE id = new.id;
        END;

        -- A virtual table cannot be STRICT.
        CREATE VIRTUAL TABLE note_search USING fts5(
            title, body, tags, tokenize='trigram'
        );
        CREATE TRIGGER note_search_insert AFTER INSERT ON notes BEGIN
            INSERT INTO note_search(rowid, title, body, tags)
            VALUES (new.rowid, new.title, CASE WHEN new.note_kind IN ('pdf', 'ink') THEN COALESCE(new.pdf_text, '') ELSE new.body END, '');
        END;
        CREATE TRIGGER note_search_delete AFTER DELETE ON notes BEGIN
            DELETE FROM note_search WHERE rowid = old.rowid;
        END;
        CREATE TRIGGER note_search_update AFTER UPDATE OF title, body, pdf_text, note_kind ON notes BEGIN
            UPDATE note_search SET title = new.title,
                body = CASE WHEN new.note_kind IN ('pdf', 'ink') THEN COALESCE(new.pdf_text, '') ELSE new.body END
            WHERE rowid = new.rowid;
        END;
        CREATE TRIGGER note_search_tag_insert AFTER INSERT ON note_tags BEGIN
            UPDATE note_search SET tags = COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = new.note_id), '')
            WHERE rowid = (SELECT rowid FROM notes WHERE id = new.note_id);
        END;
        CREATE TRIGGER note_search_tag_delete AFTER DELETE ON note_tags BEGIN
            UPDATE note_search SET tags = COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = old.note_id), '')
            WHERE rowid = (SELECT rowid FROM notes WHERE id = old.note_id);
        END;
        CREATE TRIGGER note_search_tag_update AFTER UPDATE ON note_tags BEGIN
            UPDATE note_search SET tags = COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = old.note_id), '')
            WHERE rowid = (SELECT rowid FROM notes WHERE id = old.note_id);
            UPDATE note_search SET tags = COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = new.note_id), '')
            WHERE rowid = (SELECT rowid FROM notes WHERE id = new.note_id);
        END;

        -- Plugin data values a plugin can search by, derived from
        -- `plugin_data_state`: JSON strings of up to 255 bytes and numbers,
        -- stored decoded so they order as values. The triggers mark a note
        -- whose data changed in `note_plugin_data_stale`, and
        -- `plugin_data::settle` derives it again before anything reads here,
        -- so a write path that forgets to settle makes this late, never wrong.
        CREATE TABLE note_plugin_data (
            note_id   TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            plugin_id TEXT NOT NULL,
            key       TEXT NOT NULL,
            value     ANY  NOT NULL,
            PRIMARY KEY (note_id, plugin_id, key)
        ) STRICT;
        CREATE INDEX idx_note_plugin_data_find
            ON note_plugin_data(plugin_id, key, value, note_id);
        CREATE TABLE note_plugin_data_stale (note_id TEXT PRIMARY KEY) STRICT;
        CREATE TRIGGER note_plugin_data_insert AFTER INSERT ON notes
            WHEN new.plugin_data_state IS NOT NULL
        BEGIN
            INSERT INTO note_plugin_data_stale SELECT new.id
                WHERE NOT EXISTS (SELECT 1 FROM note_plugin_data_stale WHERE note_id = new.id);
        END;
        CREATE TRIGGER note_plugin_data_update AFTER UPDATE OF plugin_data_state ON notes
            WHEN new.plugin_data_state IS NOT old.plugin_data_state
        BEGIN
            INSERT INTO note_plugin_data_stale SELECT new.id
                WHERE NOT EXISTS (SELECT 1 FROM note_plugin_data_stale WHERE note_id = new.id);
        END;

        -- Local history, never synced: a restore converges across devices
        -- because it is applied as an ordinary edit. `body` is the
        -- DEFLATE-compressed markdown and `size` its uncompressed length.
        -- `ref_created` copies the restore target's time, so that the label
        -- still renders once the target has aged out. `origin` says whether
        -- the change was made here or arrived through sync.
        CREATE TABLE note_versions (
            id             TEXT PRIMARY KEY,
            note_id        TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            created        INTEGER NOT NULL CHECK (created > 0),
            note_kind      TEXT NOT NULL,
            action         TEXT NOT NULL DEFAULT 'edited'
                           CHECK (action IN ('created', 'edited', 'reverted')),
            label          TEXT,
            ref_version_id TEXT,
            ref_created    INTEGER CHECK (ref_created > 0),
            words_added    INTEGER NOT NULL DEFAULT 0,
            words_removed  INTEGER NOT NULL DEFAULT 0,
            tokens_added   INTEGER NOT NULL DEFAULT 0,
            tokens_removed INTEGER NOT NULL DEFAULT 0,
            body           BLOB NOT NULL,
            size           INTEGER NOT NULL,
            origin         TEXT NOT NULL DEFAULT 'local'
                           CHECK (origin IN ('local', 'remote'))
        ) STRICT;
        CREATE INDEX idx_note_versions_note ON note_versions(note_id, created DESC);

        -- An attachment is keyed by its space and its id, and its id never
        -- changes: a note moved to another space takes a copy of each
        -- attachment it shows under the same id, so nothing in the note is
        -- rewritten. A note finds an attachment in its own space only.
        -- An asset lives while a note of its space names it in `asset_refs`.
        -- `owning_note_id` is only the note that created it: it is on the
        -- sync wire, and ON DELETE SET NULL keeps it from deciding when the
        -- blob dies.
        -- `content_hash` is the sha256 of `bytes`. A lookup by hash always
        -- includes the space: matching across spaces would reuse a vault
        -- asset inside a shared folder and push it to its members.
        CREATE TABLE assets (
            id             TEXT NOT NULL,
            owning_note_id TEXT REFERENCES notes(id) ON DELETE SET NULL,
            mime_type      TEXT NOT NULL,
            bytes          BLOB NOT NULL,
            size           INTEGER NOT NULL,
            content_hash   TEXT NOT NULL,
            created        INTEGER NOT NULL CHECK (created > 0),
            modified       INTEGER NOT NULL CHECK (modified > 0),
            rev            INTEGER NOT NULL DEFAULT 1 CHECK (rev > 0),
            pushed_rev     INTEGER NOT NULL DEFAULT 0 CHECK (pushed_rev >= 0 AND pushed_rev <= rev),
            space_id       TEXT NOT NULL DEFAULT 'vault' REFERENCES spaces(id),
            unknown_fields BLOB,
            PRIMARY KEY (space_id, id)
        ) STRICT;
        CREATE INDEX idx_assets_owning_note ON assets(owning_note_id);
        CREATE INDEX idx_assets_unpushed ON assets(space_id) WHERE rev > pushed_rev;
        -- Not UNIQUE. Two devices that attach the same file offline each
        -- upload an item of their own, and a pull has to store both: notes
        -- name an attachment by id. A move between spaces, a PDF import and
        -- a backup merge keep ids for the same reason.
        CREATE INDEX idx_assets_space_hash ON assets(space_id, content_hash);
        CREATE INDEX idx_assets_id ON assets(id);

        -- The note `note_id` shows the attachment `asset_id` of its own
        -- space, wherever that note is: a move changes no row here.
        CREATE TABLE asset_refs (
            asset_id TEXT NOT NULL,
            note_id  TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            PRIMARY KEY (asset_id, note_id)
        ) STRICT;
        CREATE INDEX idx_asset_refs_note ON asset_refs(note_id);

        -- What the asset sweep must look at again: notes whose content or
        -- history changed or that gained a reference row, and assets that
        -- lost one. Triggers catch every write path, sync included;
        -- `modified` can't, since a pull stores the sending device's time.
        -- No INSERT OR IGNORE: inside a trigger, the firing statement's
        -- conflict policy (an upsert's included) replaces it.
        CREATE TABLE asset_sweep_notes (note_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
        CREATE TABLE asset_sweep_assets (asset_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
        CREATE TRIGGER asset_sweep_note_insert AFTER INSERT ON notes
            WHEN new.note_kind = 'markdown'
        BEGIN
            INSERT INTO asset_sweep_notes SELECT new.id
                WHERE NOT EXISTS (SELECT 1 FROM asset_sweep_notes WHERE note_id = new.id);
        END;
        CREATE TRIGGER asset_sweep_note_update
            AFTER UPDATE OF body, yrs_state, note_kind ON notes
            WHEN new.note_kind = 'markdown'
        BEGIN
            INSERT INTO asset_sweep_notes SELECT new.id
                WHERE NOT EXISTS (SELECT 1 FROM asset_sweep_notes WHERE note_id = new.id);
        END;
        CREATE TRIGGER asset_sweep_version_delete AFTER DELETE ON note_versions
            WHEN old.note_kind = 'markdown'
        BEGIN
            INSERT INTO asset_sweep_notes SELECT old.note_id
                WHERE NOT EXISTS (SELECT 1 FROM asset_sweep_notes WHERE note_id = old.note_id);
        END;
        CREATE TRIGGER asset_sweep_ref_insert AFTER INSERT ON asset_refs
            WHEN (SELECT note_kind FROM notes WHERE id = new.note_id) = 'markdown'
        BEGIN
            INSERT INTO asset_sweep_notes SELECT new.note_id
                WHERE NOT EXISTS (SELECT 1 FROM asset_sweep_notes WHERE note_id = new.note_id);
        END;
        CREATE TRIGGER asset_sweep_ref_delete AFTER DELETE ON asset_refs
        BEGIN
            INSERT INTO asset_sweep_assets SELECT old.asset_id
                WHERE NOT EXISTS (SELECT 1 FROM asset_sweep_assets WHERE asset_id = old.asset_id);
        END;

        CREATE TABLE pdf_page_text (
            space_id           TEXT NOT NULL,
            asset_id           TEXT NOT NULL,
            page_index         INTEGER NOT NULL,
            extraction_version INTEGER NOT NULL DEFAULT 1,
            text               TEXT NOT NULL,
            PRIMARY KEY (space_id, asset_id, page_index, extraction_version),
            FOREIGN KEY (space_id, asset_id) REFERENCES assets(space_id, id)
                ON DELETE CASCADE ON UPDATE CASCADE
        ) STRICT;

        -- `data` is JSON owned by the frontend: { width, height, strokes[] }.
        CREATE TABLE signatures (
            id           TEXT PRIMARY KEY,
            data         TEXT NOT NULL,
            created      INTEGER NOT NULL CHECK (created > 0),
            modified     INTEGER NOT NULL CHECK (modified > 0),
            rev          INTEGER NOT NULL DEFAULT 1 CHECK (rev > 0),
            pushed_rev   INTEGER NOT NULL DEFAULT 0 CHECK (pushed_rev >= 0 AND pushed_rev <= rev),
            unknown_fields BLOB
        ) STRICT;
        CREATE INDEX idx_signatures_unpushed ON signatures(id) WHERE rev > pushed_rev;

        -- The notes this account marked as favourites. A favourite is the
        -- account's own: it syncs as an item of the vault, never of a shared
        -- folder, so each member of a folder keeps their own. The note may be
        -- in any space, or not on this device yet. `id` is the note's.
        -- Unmarking deletes the row.
        CREATE TABLE favourites (
            id             TEXT PRIMARY KEY,
            created        INTEGER NOT NULL CHECK (created > 0),
            rev            INTEGER NOT NULL DEFAULT 1 CHECK (rev > 0),
            pushed_rev     INTEGER NOT NULL DEFAULT 0 CHECK (pushed_rev >= 0 AND pushed_rev <= rev),
            unknown_fields BLOB
        ) STRICT;
        CREATE INDEX idx_favourites_unpushed ON favourites(id) WHERE rev > pushed_rev;

        -- What this device knows of the server's items, one row per item of
        -- a space. A `live` item is the row `row_id` of its kind at `etag`,
        -- the revision last merged here; a row has at most one, in its own
        -- space, and a row without one has not been sent there yet. A
        -- `retiring` item is one this device still has to delete on the
        -- server. Its `etag` is the revision this device had merged: a delete
        -- of any other would take content with it that this device never
        -- saw, and one without is not sent until a pulled item confirms it.
        -- While its row is in another space with no live item there yet, the
        -- delete is the first half of a move (`sync::push`). `deleted_at` is
        -- set on a delete for good: when it was, as a move's `moved_at`.
        -- An attachment has one live item per space it is in, so its key
        -- includes the space.
        -- `held` marks the item of a folder copy that a delete for good
        -- reached while something was still in it: the copy keeps the item
        -- if it still holds something once every space has been pulled
        -- (`sync::claim::drop_emptied_folders`).
        CREATE TABLE sync_items (
            space_id   TEXT NOT NULL REFERENCES spaces(id),
            uid        TEXT NOT NULL,
            kind       TEXT NOT NULL CHECK (kind IN ('note', 'folder', 'asset', 'signature', 'favourite')),
            state      TEXT NOT NULL CHECK (state IN ('live', 'retiring')),
            row_id     TEXT,
            etag       TEXT,
            deleted_at INTEGER CHECK (deleted_at > 0),
            held       INTEGER NOT NULL DEFAULT 0 CHECK (held IN (0, 1)),
            PRIMARY KEY (space_id, uid),
            CHECK (held = 0 OR state = 'retiring'),
            CHECK (state = 'retiring'
                   OR (row_id IS NOT NULL AND etag IS NOT NULL AND deleted_at IS NULL))
        ) STRICT, WITHOUT ROWID;
        CREATE UNIQUE INDEX idx_sync_items_live
            ON sync_items(kind, row_id, CASE WHEN kind = 'asset' THEN space_id ELSE '' END)
            WHERE state = 'live';
        CREATE INDEX idx_sync_items_row ON sync_items(row_id);
        CREATE INDEX idx_sync_items_uid ON sync_items(uid);

        -- A row's live item goes with the row. Whoever deletes a row whose
        -- item the server should lose retires the item first.
        CREATE TRIGGER notes_item_gone AFTER DELETE ON notes BEGIN
            DELETE FROM sync_items WHERE kind = 'note' AND row_id = old.id AND state = 'live';
        END;
        CREATE TRIGGER collections_item_gone AFTER DELETE ON collections BEGIN
            DELETE FROM sync_items WHERE kind = 'folder' AND row_id = old.id AND state = 'live';
        END;
        CREATE TRIGGER assets_item_gone AFTER DELETE ON assets BEGIN
            DELETE FROM sync_items
             WHERE kind = 'asset' AND row_id = old.id AND space_id = old.space_id
               AND state = 'live';
        END;
        CREATE TRIGGER signatures_item_gone AFTER DELETE ON signatures BEGIN
            DELETE FROM sync_items WHERE kind = 'signature' AND row_id = old.id AND state = 'live';
        END;
        CREATE TRIGGER favourites_item_gone AFTER DELETE ON favourites BEGIN
            DELETE FROM sync_items WHERE kind = 'favourite' AND row_id = old.id AND state = 'live';
        END;

        -- `unknown_fields` on every synced table holds the fields of the
        -- last pulled payload that this version does not know (a msgpack
        -- map, NULL for none). Only a pull writes it, and a
        -- push sends it back unchanged, so it counts toward no `rev`.
        -- `rev` counts a row's changes that other devices should get, and
        -- `pushed_rev` is the one the server last took from here or this
        -- device last took from the server: a row needs pushing while
        -- `rev > pushed_rev`. These triggers count every change to what an
        -- item carries. A write that records sync, applying a pulled item or
        -- acknowledging a push, sets `rev` or `pushed_rev` itself and so is
        -- not counted (`sync_items::SYNCED`). Losing an owner to a deleted note is
        -- not a change of an attachment.
        CREATE TRIGGER notes_rev AFTER UPDATE ON notes
            WHEN new.rev = old.rev AND new.pushed_rev = old.pushed_rev AND (
                 new.parent_collection_id IS NOT old.parent_collection_id
              OR new.title IS NOT old.title OR new.body IS NOT old.body
              OR new.position IS NOT old.position OR new.created IS NOT old.created
              OR new.modified IS NOT old.modified OR new.trashed_at IS NOT old.trashed_at
              OR new.note_kind IS NOT old.note_kind
              OR new.yrs_state IS NOT old.yrs_state OR new.tags_state IS NOT old.tags_state
              OR new.plugin_data_state IS NOT old.plugin_data_state
              OR new.space_id IS NOT old.space_id OR new.moved_at IS NOT old.moved_at
              OR new.carry_gen IS NOT old.carry_gen OR new.carry_depth IS NOT old.carry_depth
              OR new.carried_at IS NOT old.carried_at)
        BEGIN
            UPDATE notes SET rev = rev + 1 WHERE id = new.id;
        END;
        CREATE TRIGGER collections_rev AFTER UPDATE ON collections
            WHEN new.rev = old.rev AND new.pushed_rev = old.pushed_rev AND (
                 new.parent_collection_id IS NOT old.parent_collection_id
              OR new.name IS NOT old.name OR new.position IS NOT old.position
              OR new.created IS NOT old.created OR new.modified IS NOT old.modified
              OR new.trashed_at IS NOT old.trashed_at OR new.space_id IS NOT old.space_id
              OR new.moved_at IS NOT old.moved_at OR new.carry_gen IS NOT old.carry_gen
              OR new.carry_depth IS NOT old.carry_depth OR new.carried_at IS NOT old.carried_at)
        BEGIN
            UPDATE collections SET rev = rev + 1 WHERE id = new.id;
        END;
        CREATE TRIGGER assets_rev AFTER UPDATE ON assets
            WHEN new.rev = old.rev AND new.pushed_rev = old.pushed_rev AND (
                 (new.owning_note_id IS NOT old.owning_note_id AND new.owning_note_id IS NOT NULL)
              OR new.mime_type IS NOT old.mime_type OR new.bytes IS NOT old.bytes
              OR new.size IS NOT old.size OR new.created IS NOT old.created
              OR new.modified IS NOT old.modified OR new.space_id IS NOT old.space_id)
        BEGIN
            UPDATE assets SET rev = rev + 1 WHERE space_id = new.space_id AND id = new.id;
        END;
        CREATE TRIGGER signatures_rev AFTER UPDATE ON signatures
            WHEN new.rev = old.rev AND new.pushed_rev = old.pushed_rev AND (
                 new.data IS NOT old.data OR new.created IS NOT old.created
              OR new.modified IS NOT old.modified)
        BEGIN
            UPDATE signatures SET rev = rev + 1 WHERE id = new.id;
        END;

        -- Moves this device saw in a pull that nothing here was waiting
        -- for yet: the item `uid` of the space `space_id` was deleted, moved
        -- to `to_uid` of `to_space` (a collection uid), or for good when
        -- those are NULL, with the order of that move and the row it says it
        -- was, and the item it had come from (`from_*`). A row that later
        -- learns it was moved to that item goes on from here
        -- (`sync::claim`). Only kept while a pull still holds items back, or
        -- while the row is still at home in the item it came from: its own
        -- delete may not have been met yet (`sync::quarantine`).
        CREATE TABLE moves_seen (
            space_id    TEXT NOT NULL REFERENCES spaces(id),
            uid         TEXT NOT NULL,
            to_space    TEXT,
            to_uid      TEXT,
            moved_at    INTEGER NOT NULL,
            carry_gen   INTEGER NOT NULL,
            carry_depth INTEGER NOT NULL,
            carried_at  INTEGER NOT NULL,
            row_id      TEXT,
            from_space  TEXT,
            from_uid    TEXT,
            PRIMARY KEY (space_id, uid)
        ) STRICT, WITHOUT ROWID;

        -- Notes deleted for good, by id, in the space they were deleted in:
        -- this device deleted them, or a pull saw their item deleted for
        -- good. A link to one reads as deleted rather than as a note this
        -- device never had. Each space keeps its own records and they go
        -- with it, so one space's say never removes another's
        -- (`deleted_notes`).
        CREATE TABLE deleted_notes (
            space_id   TEXT NOT NULL REFERENCES spaces(id),
            id         TEXT NOT NULL,
            deleted_at INTEGER NOT NULL CHECK (deleted_at > 0),
            PRIMARY KEY (space_id, id)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX idx_deleted_notes_id ON deleted_notes(id);
        -- A note that is here again, revived by an edit, moved back or
        -- restored from a backup, is no longer deleted anywhere.
        CREATE TRIGGER notes_undeleted AFTER INSERT ON notes BEGIN
            DELETE FROM deleted_notes WHERE id = new.id;
        END;

        -- Items a pull could not read, set aside so that the pull goes on:
        -- the item `uid` of the space `space_id` in the revision `etag`.
        -- `reason` names the step that failed, `kind` is what the item is
        -- when that is known. The row this device has of the item, if any,
        -- stays as it was. A later revision is tried again, and one that
        -- reads, or a push over it, ends the entry (`sync::quarantine`).
        -- Not part of a backup.
        CREATE TABLE quarantine (
            space_id TEXT NOT NULL REFERENCES spaces(id),
            uid      TEXT NOT NULL,
            etag     TEXT NOT NULL,
            reason   TEXT NOT NULL
                     CHECK (reason IN ('key', 'meta', 'kind', 'content', 'payload')),
            kind     TEXT CHECK (kind IN ('note', 'folder', 'asset', 'signature', 'favourite')),
            deleted  INTEGER NOT NULL CHECK (deleted IN (0, 1)),
            seen_at  INTEGER NOT NULL CHECK (seen_at > 0),
            PRIMARY KEY (space_id, uid)
        ) STRICT, WITHOUT ROWID;

        -- The first public key seen for each person this account shares
        -- with, so that a different one later is noticed. A name is one
        -- person on one server only. See `sharing::pins`.
        CREATE TABLE known_keys (
            server     TEXT NOT NULL,
            username   TEXT NOT NULL,
            pubkey     BLOB NOT NULL,
            first_seen INTEGER NOT NULL CHECK (first_seen > 0),
            PRIMARY KEY (server, username)
        ) STRICT, WITHOUT ROWID;

        -- Each note's live room key, sealed under a key only the signed-in
        -- session can derive, so that a signed-out device cannot enter a
        -- room. A table of its own, so that a backup can leave it out and no
        -- query for notes carries it. See `sync::room_keys`.
        CREATE TABLE room_keys (
            note_id TEXT PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
            sealed  BLOB NOT NULL
        ) STRICT, WITHOUT ROWID;

        -- `accepted_hash` is the manifest checksum that was approved; a
        -- mismatch on load disables an installed plugin until it is approved
        -- again. `signer` is the fingerprint of the accepted signing key,
        -- NULL for an unsigned plugin. `granted_permissions` is a JSON array.
        CREATE TABLE plugins (
            id                  TEXT PRIMARY KEY,
            version             TEXT NOT NULL,
            enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
            source              TEXT NOT NULL DEFAULT 'installed'
                                CHECK (source IN ('builtin', 'installed')),
            source_path         TEXT,
            accepted_hash       TEXT NOT NULL,
            granted_permissions TEXT NOT NULL DEFAULT '[]',
            last_load_error     TEXT,
            signer              TEXT,
            signature_status    TEXT NOT NULL DEFAULT 'unsigned'
                                CHECK (signature_status IN ('unsigned', 'valid', 'invalid')),
            installed_at        INTEGER NOT NULL CHECK (installed_at > 0),
            updated_at          INTEGER NOT NULL CHECK (updated_at > 0)
        ) STRICT;
        CREATE INDEX idx_plugins_enabled ON plugins(enabled) WHERE enabled = 1;

        CREATE TABLE plugin_installations (
            plugin_id  TEXT PRIMARY KEY,
            generation TEXT NOT NULL
        ) STRICT;

        -- `value` is JSON text, so a setting keeps its type.
        CREATE TABLE plugin_settings (
            plugin_id  TEXT NOT NULL,
            key        TEXT NOT NULL,
            value      TEXT NOT NULL,
            updated_at INTEGER NOT NULL CHECK (updated_at > 0),
            PRIMARY KEY (plugin_id, key)
        ) STRICT;

        -- How far one plugin export has been told about note changes, under
        -- a hash of the plugin's settings. The generation changes when it
        -- starts over, so a delivery that started before cannot move it.
        CREATE TABLE plugin_event_cursors (
            plugin_id  TEXT NOT NULL,
            export     TEXT NOT NULL,
            seq        INTEGER NOT NULL,
            generation TEXT NOT NULL,
            settings   TEXT NOT NULL,
            PRIMARY KEY (plugin_id, export)
        ) STRICT;

        -- One job per dedupe key may wait; a running or failed job with the
        -- same key is a separate row. `not_before` is when a retried job may
        -- run again.
        CREATE TABLE plugin_jobs (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            plugin_id    TEXT NOT NULL,
            dedupe_key   TEXT NOT NULL,
            payload      TEXT NOT NULL,
            prepare      TEXT NOT NULL,
            continuation TEXT NOT NULL,
            note_id      TEXT,
            page_id      TEXT,
            state        TEXT NOT NULL CHECK (state IN ('queued', 'running', 'failed')),
            attempts     INTEGER NOT NULL DEFAULT 0,
            not_before   INTEGER NOT NULL DEFAULT 0 CHECK (not_before >= 0),
            error        TEXT,
            updated_at   INTEGER NOT NULL CHECK (updated_at > 0)
        ) STRICT;
        CREATE UNIQUE INDEX idx_plugin_jobs_waiting
            ON plugin_jobs(plugin_id, dedupe_key) WHERE state = 'queued';
        CREATE INDEX idx_plugin_jobs_plugin ON plugin_jobs(plugin_id, state, not_before);

        CREATE TABLE ink_recognizer (
            id        INTEGER PRIMARY KEY CHECK (id = 1),
            plugin_id TEXT NOT NULL
        ) STRICT;

        -- `word_folded` is the lowercase form and carries the uniqueness, so
        -- that "Mindstream" after "mindstream" is not a second row.
        CREATE TABLE custom_dictionary (
            word        TEXT NOT NULL,
            word_folded TEXT NOT NULL PRIMARY KEY,
            created     INTEGER NOT NULL CHECK (created > 0)
        ) STRICT;
    "#,
    },
    Migration {
        to: 2,
        sql: r#"
        -- The `rev` a plugin data write left on a note that had nothing else
        -- to push (`plugin_data`). While `rev` is still that, a pull
        -- takes the name and place it brings: this device changed neither.
        ALTER TABLE notes ADD COLUMN data_rev INTEGER NOT NULL DEFAULT 0
            CHECK (data_rev >= 0);
    "#,
    },
    Migration {
        to: 3,
        sql: r#"
        -- A summary reads the note's space too (`notes::NoteSummary`).
        DROP INDEX idx_notes_summary;
        CREATE INDEX idx_notes_summary ON notes(
            parent_collection_id, position, title, id, created, modified,
            trashed_at, space_id, note_kind
        );
    "#,
    },
    Migration {
        to: 4,
        sql: r#"
        -- The 0.4 import made these when it ran; nothing reads them since
        -- the import was removed in 0.5.2.
        DROP TABLE IF EXISTS old_vault_import;
        DROP TABLE IF EXISTS old_vault_rows;
        DROP TABLE IF EXISTS old_vault_baseline;
        DROP TABLE IF EXISTS old_vault_shared;
        DROP TABLE IF EXISTS old_vault_body_only;
    "#,
    },
    Migration {
        to: 5,
        sql: r#"
        -- The version of the note's shape, NULL for none (`note_schema`).
        -- A pull and a push carry it as the payload's `payload_schema`.
        ALTER TABLE notes ADD COLUMN payload_schema INTEGER
            CHECK (payload_schema >= 0);
    "#,
    },
    Migration {
        to: 6,
        sql: r#"
        -- A summary says whether the note is of a version this app cannot
        -- write (`notes::NoteSummary::newer_version`).
        DROP INDEX idx_notes_summary;
        CREATE INDEX idx_notes_summary ON notes(
            parent_collection_id, position, title, id, created, modified,
            trashed_at, space_id, note_kind, payload_schema
        );
    "#,
    },
    Migration {
        to: 7,
        sql: r#"
        -- The search index holds text in NFC (`search`), so that a letter
        -- and its accent are found however a note spells them. `nfc` is a
        -- function of ours, see `search::install`.
        DROP TRIGGER note_search_insert;
        DROP TRIGGER note_search_update;
        DROP TRIGGER note_search_tag_insert;
        DROP TRIGGER note_search_tag_delete;
        DROP TRIGGER note_search_tag_update;
        CREATE TRIGGER note_search_insert AFTER INSERT ON notes BEGIN
            INSERT INTO note_search(rowid, title, body, tags)
            VALUES (new.rowid, nfc(new.title), nfc(CASE WHEN new.note_kind IN ('pdf', 'ink') THEN COALESCE(new.pdf_text, '') ELSE new.body END), '');
        END;
        CREATE TRIGGER note_search_update AFTER UPDATE OF title, body, pdf_text, note_kind ON notes BEGIN
            UPDATE note_search SET title = nfc(new.title),
                body = nfc(CASE WHEN new.note_kind IN ('pdf', 'ink') THEN COALESCE(new.pdf_text, '') ELSE new.body END)
            WHERE rowid = new.rowid;
        END;
        CREATE TRIGGER note_search_tag_insert AFTER INSERT ON note_tags BEGIN
            UPDATE note_search SET tags = nfc(COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = new.note_id), ''))
            WHERE rowid = (SELECT rowid FROM notes WHERE id = new.note_id);
        END;
        CREATE TRIGGER note_search_tag_delete AFTER DELETE ON note_tags BEGIN
            UPDATE note_search SET tags = nfc(COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = old.note_id), ''))
            WHERE rowid = (SELECT rowid FROM notes WHERE id = old.note_id);
        END;
        CREATE TRIGGER note_search_tag_update AFTER UPDATE ON note_tags BEGIN
            UPDATE note_search SET tags = nfc(COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = old.note_id), ''))
            WHERE rowid = (SELECT rowid FROM notes WHERE id = old.note_id);
            UPDATE note_search SET tags = nfc(COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = new.note_id), ''))
            WHERE rowid = (SELECT rowid FROM notes WHERE id = new.note_id);
        END;
        UPDATE note_search SET title = nfc(title), body = nfc(body), tags = nfc(tags)
            WHERE nfc(title) <> title OR nfc(body) <> body OR nfc(tags) <> tags;
    "#,
    },
    Migration {
        to: 8,
        sql: r#"
        -- The revision of a live item that this device pushed and no pull has
        -- listed since. While it is the item's `etag`, the pull need not
        -- fetch it (`sync::pull`).
        ALTER TABLE sync_items ADD COLUMN pushed_etag TEXT;
        CREATE INDEX idx_sync_items_pushed ON sync_items(space_id)
            WHERE pushed_etag IS NOT NULL;
    "#,
    },
    Migration {
        to: 9,
        sql: r#"
        -- How long the account keeps its trash (`trash_retention`), in days,
        -- 0 for forever. `days` is the vault record's value when a sync last
        -- read it, NULL while nobody has chosen one, and `read_at` when a
        -- sync of this run last stood by it. `pick` is this device's change,
        -- not sent yet. `offered` says that the setting the device had when
        -- it signed in has been taken into account. Signing out moves `days`
        -- to `had`, so that only a setting changed since then is offered.
        CREATE TABLE trash_retention (
            id      INTEGER PRIMARY KEY CHECK (id = 1),
            days    INTEGER CHECK (days >= 0),
            read_at INTEGER CHECK (read_at > 0),
            pick    INTEGER CHECK (pick >= 0),
            had     INTEGER CHECK (had >= 0),
            offered INTEGER NOT NULL DEFAULT 0 CHECK (offered IN (0, 1))
        ) STRICT;
        INSERT INTO trash_retention (id) VALUES (1);
    "#,
    },
    Migration {
        to: 10,
        sql: r#"
        -- A folder taken out of the trash while another device deletes it
        -- for good (`restored`). `trashed_rev` and `restored_rev` are `rev`
        -- as it was when the folder went to the trash and when it came out:
        -- above `pushed_rev`, no sync has sent that. `restored_at` is when
        -- one sent the restore.
        ALTER TABLE collections ADD COLUMN trashed_rev INTEGER NOT NULL DEFAULT 0;
        -- Any unsent change to a trashed folder may be the trashing.
        UPDATE collections SET trashed_rev = rev
            WHERE trashed_at IS NOT NULL AND rev > pushed_rev;
        ALTER TABLE collections ADD COLUMN restored_rev INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE collections ADD COLUMN restored_at INTEGER NOT NULL DEFAULT 0;
        -- A queued delete for good of a row that was in the trash with a
        -- folder, or is that folder, as the server had it. `from_folder` is
        -- the folder the row was in, unless it was trashed itself.
        ALTER TABLE sync_items ADD COLUMN from_trash INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE sync_items ADD COLUMN from_folder TEXT;
        CREATE INDEX idx_sync_items_from_folder ON sync_items(from_folder)
            WHERE from_folder IS NOT NULL;
        CREATE INDEX idx_sync_items_from_trash ON sync_items(row_id)
            WHERE state = 'retiring' AND from_trash = 1;
        -- The next pull starts over: items passed over before count now. 2
        -- while it does, so that a pull that fails is tried again.
        ALTER TABLE spaces ADD COLUMN read_again INTEGER NOT NULL DEFAULT 0;
    "#,
    },
    Migration {
        to: 11,
        sql: r#"
        -- Only what is in the trash. With every note in it, SQLite took it
        -- for each query of notes outside the trash, and so read them all.
        DROP INDEX idx_notes_trashed;
        CREATE INDEX idx_notes_trashed ON notes(trashed_at) WHERE trashed_at IS NOT NULL;
        -- Notes whose text is still to be extracted (`pdf_text`).
        CREATE INDEX idx_notes_without_pdf_text ON notes(id)
            WHERE note_kind IN ('pdf', 'ink') AND pdf_text IS NULL;
        -- Notes that wait for an item of another space (`sync::claim`).
        CREATE INDEX idx_notes_waiting ON notes(awaits_space, awaits_uid)
            WHERE claim != 'home';
        -- `claim` is no part of a summary. With it, a sync can compare each
        -- note's space with its folder's (`sync::claim`) in the index alone.
        DROP INDEX idx_notes_summary;
        CREATE INDEX idx_notes_summary ON notes(
            parent_collection_id, position, title, id, created, modified,
            trashed_at, space_id, note_kind, payload_schema, claim
        );
    "#,
    },
    Migration {
        to: 12,
        sql: r#"
        -- Indexing a long note takes much longer than saving it, so a change
        -- only marks the note here, by its rowid. The next search indexes it
        -- (`search::settle`), or the next note marked: no more than one is
        -- ever left for a search, whoever writes.
        CREATE TABLE note_search_stale (note INTEGER PRIMARY KEY) STRICT;
        CREATE VIEW note_search_text(note, title, body, tags) AS
        SELECT rowid, nfc(title),
               nfc(CASE WHEN note_kind IN ('pdf', 'ink') THEN COALESCE(pdf_text, '') ELSE body END),
               nfc(COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = notes.id), ''))
          FROM notes;
        -- No REPLACE: in a trigger, SQLite puts the conflict rule of the
        -- statement that fired it in place of the trigger's own.
        CREATE TRIGGER note_search_settle AFTER INSERT ON note_search_stale BEGIN
            DELETE FROM note_search
             WHERE rowid IN (SELECT note FROM note_search_stale WHERE note <> new.note);
            INSERT INTO note_search(rowid, title, body, tags)
            SELECT t.note, t.title, t.body, t.tags
              FROM note_search_stale s CROSS JOIN note_search_text t ON t.note = s.note
             WHERE s.note <> new.note;
            DELETE FROM note_search_stale WHERE note <> new.note;
        END;

        DROP TRIGGER note_search_insert;
        DROP TRIGGER note_search_update;
        DROP TRIGGER note_search_delete;
        DROP TRIGGER note_search_tag_insert;
        DROP TRIGGER note_search_tag_delete;
        DROP TRIGGER note_search_tag_update;
        CREATE TRIGGER note_search_insert AFTER INSERT ON notes BEGIN
            INSERT INTO note_search_stale SELECT new.rowid
             WHERE NOT EXISTS (SELECT 1 FROM note_search_stale WHERE note = new.rowid);
        END;
        CREATE TRIGGER note_search_update AFTER UPDATE OF title, body, pdf_text, note_kind ON notes
        WHEN new.title IS NOT old.title OR new.body IS NOT old.body
          OR new.pdf_text IS NOT old.pdf_text OR new.note_kind IS NOT old.note_kind BEGIN
            INSERT INTO note_search_stale SELECT new.rowid
             WHERE NOT EXISTS (SELECT 1 FROM note_search_stale WHERE note = new.rowid);
        END;
        CREATE TRIGGER note_search_delete AFTER DELETE ON notes BEGIN
            DELETE FROM note_search WHERE rowid = old.rowid;
            DELETE FROM note_search_stale WHERE note = old.rowid;
        END;
        CREATE TRIGGER note_search_tag_insert AFTER INSERT ON note_tags BEGIN
            INSERT INTO note_search_stale SELECT rowid FROM notes WHERE id = new.note_id
               AND NOT EXISTS (SELECT 1 FROM note_search_stale WHERE note = notes.rowid);
        END;
        CREATE TRIGGER note_search_tag_delete AFTER DELETE ON note_tags BEGIN
            INSERT INTO note_search_stale SELECT rowid FROM notes WHERE id = old.note_id
               AND NOT EXISTS (SELECT 1 FROM note_search_stale WHERE note = notes.rowid);
        END;
        CREATE TRIGGER note_search_tag_update AFTER UPDATE ON note_tags BEGIN
            INSERT INTO note_search_stale SELECT rowid FROM notes WHERE id IN (old.note_id, new.note_id)
               AND NOT EXISTS (SELECT 1 FROM note_search_stale WHERE note = notes.rowid);
        END;
    "#,
    },
    Migration {
        to: 13,
        sql: r#"
        -- Attachments a note made here from the note `source_id` of another
        -- space lacks, as they had not reached that space `from_space` on
        -- this device (`sharing::bring_awaited_asset`).
        CREATE TABLE awaited_assets (
            note_id    TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            asset_id   TEXT NOT NULL,
            source_id  TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
            from_space TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
            PRIMARY KEY (note_id, asset_id)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX idx_awaited_assets_source ON awaited_assets(source_id);
    "#,
    },
    Migration {
        to: 14,
        sql: r#"
        -- When the last sync went through, by the server's clock where its
        -- answer named the time. What goes to the trash is not stamped
        -- earlier (`tree_batch::trash_row`). Unlike `read_at` it stays when
        -- the app starts and when the account signs out.
        ALTER TABLE trash_retention ADD COLUMN synced_at INTEGER CHECK (synced_at > 0);
        UPDATE trash_retention SET synced_at = read_at;
    "#,
    },
];

/// What a database file is to this app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lineage {
    /// Nothing in it yet.
    Empty,
    /// Ours, at a schema version this app knows.
    Current,
    /// Ours, written by a newer app.
    Newer(u32),
    /// From before the baseline, or not a Mindstream database at all.
    Obsolete,
}

pub fn lineage(conn: &Connection) -> AppResult<Lineage> {
    let application_id: i32 = conn.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if application_id == APPLICATION_ID {
        return Ok(if version > latest_version() {
            Lineage::Newer(version)
        } else {
            Lineage::Current
        });
    }
    let objects: i64 =
        conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |row| row.get(0))?;
    Ok(if application_id == 0 && version == 0 && objects == 0 {
        Lineage::Empty
    } else {
        Lineage::Obsolete
    })
}

/// Bring a database to the latest schema, put this app's rule for note
/// versions (`note_schema`) and its search function (`search`) on the
/// connection, and say whether it was empty before. One that is not of this lineage, or that a newer app wrote, is
/// refused and left untouched: what to do with such a file is the caller's
/// decision.
pub fn run(conn: &mut Connection) -> AppResult<bool> {
    run_seeded(conn, |_| Ok(()))
}

/// `run`, with what a new database starts with. `seed` lands in the commit
/// that creates the schema, so a start cut short leaves an empty database to
/// create again rather than one that never gets its first notes.
pub fn run_seeded(
    conn: &mut Connection,
    seed: impl FnOnce(&Connection) -> AppResult<()>,
) -> AppResult<bool> {
    let created = match lineage(conn)? {
        Lineage::Empty => true,
        Lineage::Current => false,
        Lineage::Newer(version) => {
            return Err(AppError::Refused {
                reason: REASON_DATABASE_NEWER,
                message: format!(
                    "This data was written by a newer version of Mindstream (schema {version}, \
                     this version reads up to {}). Update the app to open it.",
                    latest_version()
                ),
            })
        }
        Lineage::Obsolete => {
            return Err(AppError::Refused {
                reason: REASON_DATABASE_OBSOLETE,
                message: "This data was written by an older version of Mindstream that this \
                          version cannot read."
                    .into(),
            })
        }
    };
    let current: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    log::info!("[db] current schema version = {current}");

    crate::search::install(conn)?;

    // A migration may rebuild a table that others reference, which SQLite
    // rejects mid-way with enforcement on. The pragma is a no-op inside a
    // transaction, so it is toggled around the loop.
    conn.pragma_update(None, "foreign_keys", "OFF")?;

    // One commit for all of them: each costs a journal flush, which on the
    // browser's OPFS takes tens of milliseconds, and a new vault runs them all.
    let tx = conn.transaction()?;
    for m in MIGRATIONS {
        if m.to > current {
            log::info!("[db] applying migration to v{}", m.to);
            tx.execute_batch(m.sql)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", m.to)?;
        }
    }
    if created {
        seed(&tx)?;
    }
    // Enforcement was off for the migrations only. The check reads the whole
    // database, so a start that migrated nothing goes without.
    if current < latest_version() {
        check_foreign_keys(&tx)?;
    }
    tx.commit()?;

    conn.pragma_update(None, "foreign_keys", "ON")?;
    crate::note_schema::install(conn)?;
    Ok(created)
}

/// Fail if any row violates a foreign key, naming what broke.
pub fn check_foreign_keys(conn: &Connection) -> AppResult<()> {
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let violations = stmt
        .query_map([], |row| {
            // (child table, child rowid, parent table, index of the failing FK)
            let table: String = row.get(0)?;
            let rowid: Option<i64> = row.get(1)?;
            let parent: String = row.get(2)?;
            let fkid: i64 = row.get(3)?;
            Ok(format!(
                "{table}(rowid={}) -> {parent} [fk #{fkid}]",
                rowid.map(|r| r.to_string()).unwrap_or_else(|| "?".into())
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    if violations.is_empty() {
        return Ok(());
    }

    // Cap the detail: a broken cascade can produce thousands of rows, and the
    // first handful identify the relationship just as well as all of them.
    let shown = violations.len().min(10);
    let mut detail = violations[..shown].join(", ");
    if violations.len() > shown {
        detail.push_str(&format!(", … and {} more", violations.len() - shown));
    }
    Err(AppError::InvalidArg(format!(
        "database failed its foreign-key check ({} violation(s)): {detail}",
        violations.len()
    )))
}

/// The schema version of a fully migrated database.
pub fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |migration| migration.to)
}

#[cfg(test)]
mod fk_check_tests {
    use super::*;

    /// A clean, migrated database has no violations.
    #[test]
    fn passes_on_a_freshly_migrated_database() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).expect("migrations + fk check");
        check_foreign_keys(&conn).expect("no violations");
    }

    /// Insert an orphan behind SQLite's back: enforcement off, so the row
    /// lands, exactly like a migration that rebuilds a referenced table
    /// and leaves a dangling child.
    fn orphan(conn: &Connection) {
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified)
             VALUES ('orphan', 'no-such-folder', 'T', '', 0, 1, 1)",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    }

    #[test]
    fn a_start_checks_the_whole_database_only_when_it_migrates() {
        let mut conn = Connection::open_in_memory().unwrap();
        let checks = |conn: &mut Connection| {
            crate::db::statements_of(conn, |conn| run(conn).unwrap())
                .iter()
                .filter(|sql| sql.contains("foreign_key_check"))
                .count()
        };
        assert_eq!(checks(&mut conn), 1);
        assert_eq!(checks(&mut conn), 0);
    }

    #[test]
    fn a_migration_that_leaves_an_orphan_is_undone() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::search::install(&conn).unwrap();
        for m in MIGRATIONS.iter().filter(|m| m.to < latest_version()) {
            conn.execute_batch(m.sql).unwrap();
        }
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        let before = latest_version() - 1;
        conn.pragma_update(None, "user_version", before).unwrap();
        orphan(&conn);

        run(&mut conn).expect_err("must reject the orphan");
        let after: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn a_backup_of_this_version_is_checked_though_nothing_migrates() {
        let open = || {
            let mut conn = Connection::open_in_memory().unwrap();
            run(&mut conn).unwrap();
            conn
        };
        let live = open();
        let mut staged = open();
        crate::backup::prepare_staged(&mut staged, &live).unwrap();
        orphan(&staged);
        crate::backup::prepare_staged(&mut staged, &live).expect_err("must reject the orphan");
    }

    #[test]
    fn reports_the_offending_table_and_parent() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).unwrap();
        orphan(&conn);

        let err = check_foreign_keys(&conn).expect_err("must reject the orphan");
        let message = err.to_string();
        assert!(
            message.contains("notes"),
            "names the child table, got: {message}"
        );
        assert!(
            message.contains("collections"),
            "names the parent table, got: {message}"
        );
        assert!(
            message.contains("1 violation"),
            "counts the violations, got: {message}"
        );
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;
    use crate::db::statements_of;

    fn plan(conn: &Connection, sql: &str) -> String {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        // No parameter is bound, whatever the statement takes.
        let rows = stmt.raw_query().mapped(|row| row.get::<_, String>(3));
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join("\n")
    }

    /// The plan of the first statement `run` runs that reads `active_notes`.
    fn plan_of<T>(conn: &mut Connection, run: impl FnOnce(&mut Connection) -> T) -> String {
        let ran = statements_of(conn, run);
        let sql = ran.iter().find(|sql| sql.contains("FROM active_notes"));
        plan(conn, sql.unwrap())
    }

    /// Each of these runs again and again in the background, on a vault
    /// where nothing is left to do.
    #[test]
    fn what_runs_in_the_background_reads_an_index_and_not_every_note() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).unwrap();

        let events = plan_of(&mut conn, |conn| {
            crate::note_events::pending(conn, "p", "e", &serde_json::json!({}), None, 0, 9).unwrap()
        });
        assert!(
            events.contains("USING INDEX idx_notes_change_seq (change_seq>?)"),
            "{events}"
        );
        let texts = plan_of(&mut conn, |conn| {
            crate::pdf_text::notes_missing_text(conn).unwrap()
        });
        assert!(
            texts.contains("USING INDEX idx_notes_without_pdf_text"),
            "{texts}"
        );

        // As `sync::claim` in sync-core asks after every sync.
        for (sql, index) in [
            (
                "SELECT id, waited, awaits_space FROM notes WHERE claim != 'home'",
                "USING INDEX idx_notes_waiting",
            ),
            (
                "SELECT notes.id, p.space_id FROM notes
                   JOIN collections p ON p.id = notes.parent_collection_id
                  WHERE notes.claim = 'home' AND p.claim = 'home' AND notes.trashed_at IS NULL
                    AND notes.space_id != p.space_id",
                "USING COVERING INDEX idx_notes_summary",
            ),
            (
                "UPDATE notes SET rev = rev + 1 WHERE trashed_at IS NOT NULL AND claim = 'home'",
                "USING INDEX idx_notes_trashed",
            ),
        ] {
            let plan = plan(&conn, sql);
            assert!(plan.contains(index), "{sql}: {plan}");
        }
        assert!(plan(&conn, "SELECT id FROM notes WHERE trashed_at < ?1")
            .contains("USING INDEX idx_notes_trashed"));
    }
}

#[cfg(test)]
mod lineage_tests {
    use super::*;

    fn refusal(conn: &mut Connection) -> &'static str {
        match run(conn) {
            Err(AppError::Refused { reason, .. }) => reason,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn schema(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT sql FROM sqlite_master ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get::<_, Option<String>>(0))
            .unwrap()
            .map(|sql| sql.unwrap().unwrap_or_default())
            .collect()
    }

    #[test]
    fn an_empty_database_becomes_a_current_one_and_running_again_changes_nothing() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert_eq!(lineage(&conn).unwrap(), Lineage::Empty);
        assert!(run(&mut conn).unwrap());
        assert_eq!(lineage(&conn).unwrap(), Lineage::Current);
        let version: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, latest_version());
        let before = schema(&conn);
        assert!(!run(&mut conn).unwrap());
        assert_eq!(schema(&conn), before);
    }

    /// Any file without the application id, whatever its version: a
    /// pre-baseline vault, or some other program's database.
    #[test]
    fn a_database_from_before_the_baseline_is_refused_and_left_as_it_was() {
        for version in [0, 1, 41, 99] {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.execute_batch(
                "CREATE TABLE notes (id TEXT PRIMARY KEY, created TEXT NOT NULL);
                 INSERT INTO notes VALUES ('old', '2025-01-01T00:00:00Z');",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
            let before = schema(&conn);

            assert_eq!(lineage(&conn).unwrap(), Lineage::Obsolete);
            assert_eq!(refusal(&mut conn), REASON_DATABASE_OBSOLETE);
            assert_eq!(schema(&conn), before);
            let kept: (u32, i32) = conn
                .query_row(
                    "SELECT (SELECT user_version FROM pragma_user_version),
                            (SELECT application_id FROM pragma_application_id)",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(kept, (version, 0));
        }
    }

    #[test]
    fn a_database_from_a_newer_app_is_refused_with_a_message_to_update() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).unwrap();
        let newer = latest_version() + 1;
        conn.pragma_update(None, "user_version", newer).unwrap();
        let before = schema(&conn);

        assert_eq!(lineage(&conn).unwrap(), Lineage::Newer(newer));
        let message = run(&mut conn).unwrap_err().to_string();
        assert!(message.contains("Update the app"), "{message}");
        assert_eq!(refusal(&mut conn), REASON_DATABASE_NEWER);
        assert_eq!(schema(&conn), before);
    }

    /// A 0.5.1 database the 0.4 import ran in keeps its notes and loses
    /// the import's tables.
    #[test]
    fn the_import_tables_go_and_the_rows_stay() {
        let mut conn = Connection::open_in_memory().unwrap();
        for m in MIGRATIONS.iter().filter(|m| m.to <= 3) {
            conn.execute_batch(m.sql).unwrap();
        }
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        conn.execute_batch(
            "CREATE TABLE old_vault_import (id INTEGER PRIMARY KEY, source TEXT NOT NULL) STRICT;
             CREATE TABLE old_vault_rows (kind TEXT, row_id TEXT, PRIMARY KEY (kind, row_id)) STRICT;
             CREATE TABLE old_vault_baseline (kind TEXT, row_id TEXT, name TEXT) STRICT;
             CREATE TABLE old_vault_shared (kind TEXT, row_id TEXT, root_id TEXT) STRICT;
             CREATE TABLE old_vault_body_only (
                 note_id TEXT PRIMARY KEY REFERENCES notes (id) ON DELETE CASCADE,
                 copy_rev INTEGER
             ) STRICT;
             INSERT INTO notes (id, title, created, modified) VALUES ('n', 'Kept', 1, 1);
             INSERT INTO old_vault_rows VALUES ('note', 'n');
             INSERT INTO old_vault_body_only VALUES ('n', NULL);
             PRAGMA user_version = 3;",
        )
        .unwrap();

        assert!(!run(&mut conn).unwrap());
        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'old_vault%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        let notes: i64 = conn
            .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(notes, 1);
    }

    /// A note written before version 7, with its accents as macOS file names
    /// have them.
    #[test]
    fn decomposed_text_already_in_the_search_index_is_found_after_the_upgrade() {
        let mut conn = Connection::open_in_memory().unwrap();
        for m in MIGRATIONS.iter().filter(|m| m.to <= 6) {
            conn.execute_batch(m.sql).unwrap();
        }
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO notes (id, title, body, created, modified)
             VALUES ('n', 'Menu', 'Cafe\u{301}', 1, 1), ('m', 'Plain', 'Cafe', 1, 1);
             PRAGMA user_version = 6;",
        )
        .unwrap();

        run(&mut conn).unwrap();
        let hits = crate::search::search(&conn, "caf\u{e9}", &Default::default()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note.id, "n");
        conn.execute(
            "INSERT INTO note_search(note_search) VALUES ('integrity-check')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn a_trashing_left_unsent_by_an_older_version_is_not_known_to_the_server() {
        let mut conn = Connection::open_in_memory().unwrap();
        for m in MIGRATIONS.iter().filter(|m| m.to <= 6) {
            conn.execute_batch(m.sql).unwrap();
        }
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO collections (id, name, created, modified, trashed_at, rev, pushed_rev)
             VALUES ('unsent', '', 1, 1, 5, 2, 1), ('sent', '', 1, 1, 5, 2, 2);
             PRAGMA user_version = 6;",
        )
        .unwrap();

        run(&mut conn).unwrap();
        let known = |id| crate::restored::in_known_trash(&conn, "collections", id).unwrap();
        assert!(!known("unsent"));
        assert!(known("sent"));
    }

    #[test]
    fn a_database_of_0_5_2_keeps_the_accounts_trash_setting() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::search::install(&conn).unwrap();
        for m in MIGRATIONS.iter().filter(|m| m.to <= 12) {
            conn.execute_batch(m.sql).unwrap();
        }
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        conn.execute_batch(
            "UPDATE trash_retention SET days = 90, pick = 7, offered = 1, read_at = 1000;
             INSERT INTO notes (id, created, modified) VALUES ('n', 1, 1);
             PRAGMA user_version = 12;",
        )
        .unwrap();

        run(&mut conn).unwrap();
        let kept = crate::trash_retention::get(&conn).unwrap();
        assert_eq!((kept.days, kept.pick), (Some(90), Some(7)));
        crate::tree_batch::trash_row(&conn, "notes", "n", 5).unwrap();
        let trashed_at: i64 = conn
            .query_row("SELECT trashed_at FROM notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(trashed_at, 1000, "the last sync 0.5.2 noted");
    }

    #[test]
    fn every_table_is_strict() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).unwrap();
        let loose: Vec<String> = conn
            .prepare(
                "SELECT name FROM pragma_table_list
                  WHERE schema = 'main' AND type = 'table' AND strict = 0
                    AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'note_search%'",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(|name| name.unwrap())
            .collect();
        assert!(loose.is_empty(), "not STRICT: {loose:?}");
    }
}
