//! Schema migrations.
//!
//! `MIGRATIONS` is the canonical list, ordered by target version. On
//! startup we read `PRAGMA user_version` and apply every migration whose
//! `to` is greater than the current version, inside one transaction each.
//! Bump the version + add an entry; never edit a shipped migration.

use rusqlite::{params, Connection};

use crate::error::{AppError, AppResult};

struct Migration {
    to: u32,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        to: 1,
        sql: r#"
            CREATE TABLE collections (
                id                   TEXT PRIMARY KEY,
                parent_collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
                name                 TEXT NOT NULL,
                position             INTEGER NOT NULL DEFAULT 0,
                created              TEXT NOT NULL,
                modified             TEXT NOT NULL
            );
            CREATE INDEX idx_collections_parent ON collections(parent_collection_id);

            CREATE TABLE notes (
                id                   TEXT PRIMARY KEY,
                parent_collection_id TEXT REFERENCES collections(id) ON DELETE SET NULL,
                title                TEXT NOT NULL DEFAULT 'Untitled',
                body                 TEXT NOT NULL DEFAULT '',
                position             INTEGER NOT NULL DEFAULT 0,
                created              TEXT NOT NULL,
                modified             TEXT NOT NULL,
                trashed_at           TEXT
            );
            CREATE INDEX idx_notes_parent  ON notes(parent_collection_id);
            CREATE INDEX idx_notes_trashed ON notes(trashed_at);

            CREATE TABLE note_tags (
                note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                tag     TEXT NOT NULL,
                PRIMARY KEY (note_id, tag)
            );
        "#,
    },
    Migration {
        to: 2,
        // Special "trash" collection that's always present. Notes/folders
        // moved here are considered soft-deleted from the user's POV. The
        // huge position sentinel keeps it at the bottom of position-ordered
        // listings; the file tree also pins it last visually regardless.
        sql: r#"
            INSERT OR IGNORE INTO collections(
                id, parent_collection_id, name, position, created, modified
            ) VALUES (
                'trash', NULL, 'Trash', 9999999,
                '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z'
            );
        "#,
    },
    Migration {
        to: 3,
        // notes.parent_collection_id was created with ON DELETE SET NULL,
        // which silently moved notes to the root when their folder was
        // deleted (the user observed this as a bug — they expected the
        // notes to go with the folder). SQLite can't ALTER an existing
        // FK constraint, so we rebuild the table:
        //   create notes_v2 with the right FK -> copy -> drop old -> rename.
        // foreign_keys is toggled off around the whole run() loop so
        // note_tags doesn't refuse the temporary orphan during the swap.
        sql: r#"
            CREATE TABLE notes_v2 (
                id                   TEXT PRIMARY KEY,
                parent_collection_id TEXT REFERENCES collections(id) ON DELETE CASCADE,
                title                TEXT NOT NULL DEFAULT 'Untitled',
                body                 TEXT NOT NULL DEFAULT '',
                position             INTEGER NOT NULL DEFAULT 0,
                created              TEXT NOT NULL,
                modified             TEXT NOT NULL,
                trashed_at           TEXT
            );
            INSERT INTO notes_v2(id, parent_collection_id, title, body,
                                 position, created, modified, trashed_at)
                SELECT id, parent_collection_id, title, body,
                       position, created, modified, trashed_at FROM notes;
            DROP TABLE notes;
            ALTER TABLE notes_v2 RENAME TO notes;
            CREATE INDEX idx_notes_parent  ON notes(parent_collection_id);
            CREATE INDEX idx_notes_trashed ON notes(trashed_at);
        "#,
    },
    Migration {
        to: 4,
        // Etebase sync state. Two parallel Etebase Collections back the
        // local SQLite (one of `ms-md-folder` items, one of `ms-md-note`
        // items); see src/sync/mod.rs. Per-row columns:
        //   etebase_uid   — server-assigned item UID, NULL until first push
        //   etebase_etag  — last server etag we observed (for transaction
        //                   optimistic-concurrency checks)
        //   yrs_state     — encoded yrs Doc state (notes only); the
        //                   markdown body remains the canonical local
        //                   read view, but yrs is what crosses the wire
        //   dirty         — 1 if local row has changes not yet pushed.
        //                   Defaulting to 1 means existing pre-sync rows
        //                   get pushed up the first time the user logs in.
        //
        // sync_state holds one row per kind ('folders' | 'notes') with
        // the Etebase Collection UID we created/found and the last
        // stoken we pulled to. Tombstones queue server-side deletes
        // for items that were purged locally after they'd already been
        // synced.
        sql: r#"
            ALTER TABLE notes ADD COLUMN etebase_uid  TEXT;
            ALTER TABLE notes ADD COLUMN etebase_etag TEXT;
            ALTER TABLE notes ADD COLUMN yrs_state    BLOB;
            ALTER TABLE notes ADD COLUMN dirty        INTEGER NOT NULL DEFAULT 1;

            ALTER TABLE collections ADD COLUMN etebase_uid  TEXT;
            ALTER TABLE collections ADD COLUMN etebase_etag TEXT;
            ALTER TABLE collections ADD COLUMN dirty        INTEGER NOT NULL DEFAULT 1;

            -- Built-in 'trash' folder is a local construct; never push it.
            UPDATE collections SET dirty = 0 WHERE id = 'trash';

            CREATE TABLE sync_state (
                kind                   TEXT PRIMARY KEY,
                etebase_collection_uid TEXT,
                stoken                 TEXT
            );

            CREATE TABLE tombstones (
                kind        TEXT NOT NULL,    -- 'note' | 'folder'
                etebase_uid TEXT NOT NULL,
                queued_at   TEXT NOT NULL,
                PRIMARY KEY (kind, etebase_uid)
            );

            CREATE INDEX idx_notes_dirty       ON notes(dirty)       WHERE dirty = 1;
            CREATE INDEX idx_collections_dirty ON collections(dirty) WHERE dirty = 1;
            CREATE INDEX idx_notes_etebase_uid       ON notes(etebase_uid)       WHERE etebase_uid IS NOT NULL;
            CREATE INDEX idx_collections_etebase_uid ON collections(etebase_uid) WHERE etebase_uid IS NOT NULL;
        "#,
    },
    Migration {
        to: 5,
        // Live-collab support, two columns:
        //   crypto_key      — 32-byte AES-GCM secret used when this note's
        //                     editor connects to the collab relay. Generated
        //                     on first push and shipped to other devices via
        //                     the v2 NotePayload (see sync/mod.rs). NULL means
        //                     "not yet generated" — note hasn't been pushed
        //                     or predates this migration; live collab is
        //                     unavailable until the next push fills it in.
        //   payload_schema  — which NotePayload format the local yrs_state
        //                     uses. 1 = legacy Y.Text "body" (Rust-side diff
        //                     path); 2 = y-prosemirror XmlFragment owned by
        //                     the live editor. The editor reads this on open
        //                     to decide whether to migrate the doc.
        sql: r#"
            ALTER TABLE notes ADD COLUMN crypto_key     BLOB;
            ALTER TABLE notes ADD COLUMN payload_schema INTEGER NOT NULL DEFAULT 1;
        "#,
    },
    Migration {
        to: 6,
        // Favourite flag, replacing the mobile shell's localStorage Set
        // that pre-dated this migration. Stored as a 0/1 INTEGER (SQLite
        // has no real bool) and pushed in the v2 NotePayload as a plain
        // bool field (serde-defaulted so older payloads decode as false).
        sql: r#"
            ALTER TABLE notes ADD COLUMN favourite INTEGER NOT NULL DEFAULT 0;
            CREATE INDEX idx_notes_favourite ON notes(favourite) WHERE favourite = 1;
        "#,
    },
    Migration {
        to: 7,
        // Drop the locally-cached per-note collab key. The source of
        // truth is etebase's NotePayload.crypto_key; the editor fetches
        // it on demand via note_room_info each time a note is opened.
        // Keeping it out of SQLite makes "logged out ⇒ can't join the
        // live room" a property of the data model rather than a guard
        // we have to remember to apply at every code path.
        sql: r#"
            ALTER TABLE notes DROP COLUMN crypto_key;
        "#,
    },
    Migration {
        to: 8,
        // note_kind discriminates between note variants the editor knows
        // how to render. Values currently in use:
        //   'markdown'  — Crepe / y-prosemirror editor (the existing default)
        //   'freeform'  — drawing canvas backed by a Y.Doc
        // Stored as TEXT (instead of an INTEGER enum) so future kinds can
        // be added without renumbering and so a quick `SELECT note_kind`
        // is self-documenting when inspecting the DB by hand.
        // Defaulted to 'markdown' so every existing row decodes correctly
        // without a backfill pass.
        sql: r#"
            ALTER TABLE notes ADD COLUMN note_kind TEXT NOT NULL DEFAULT 'markdown';
        "#,
    },
    Migration {
        to: 9,
        // Freeform notes briefly stored their content as a Y.Array of
        // hand-rolled StrokeRecord items (the first-cut canvas editor).
        // The editor now embeds a third-party drawing surface whose doc
        // shape is different from the first-cut StrokeRecord format.
        // The old state can't be decoded by newer canvas editors and would
        // surface as a corrupted / empty drawing on first open.
        //
        // Wipe yrs_state for every freeform row so the canvas initialises a
        // fresh store on next open. The body column was always empty
        // for freeform notes (no markdown rendering) so it's untouched.
        // Markdown notes are unaffected.
        sql: r#"
            UPDATE notes
            SET yrs_state = NULL, payload_schema = 1, dirty = 1
            WHERE note_kind = 'freeform';
        "#,
    },
    Migration {
        to: 10,
        // Assets table for freeform-note attachments (images today, any
        // file blob the user drops onto the canvas later).
        //
        // Schema mirrors the notes table's sync model so the same
        // dirty / etebase_uid / etebase_etag flow can later push these
        // through the existing sync engine (slice 2b). For this slice
        // assets live only on the device that created them — the sync
        // columns are reserved with `dirty = 1` defaults so when we
        // wire the push, every existing row gets uploaded automatically.
        //
        //   id              client-generated UUID (`asset_<uuid>`). The
        //                   Drawing records can store this as the asset's
        //                   src URL via `mindstream-asset://<id>`, so it's
        //                   the stable cross-device identifier.
        //
        //   owning_note_id  FK with ON DELETE CASCADE so purging a
        //                   freeform note also clears its assets. A
        //                   tombstone row for each removed asset is
        //                   created at the sync layer (slice 2b);
        //                   nothing depends on cascade triggers for now.
        //
        //   bytes           raw file content. Stored locally even after
        //                   Etebase push so we don't refetch over the
        //                   network on every canvas render.
        //
        //   mime_type       carried alongside bytes so resolve() can
        //                   set the Blob's type and the browser picks
        //                   the right decoder for image/video/etc.
        //
        //   size            cached byte length. Helps future quota
        //                   logic; redundant with `length(bytes)` but
        //                   indexable.
        sql: r#"
            CREATE TABLE assets (
                id               TEXT PRIMARY KEY,
                owning_note_id   TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                mime_type        TEXT NOT NULL,
                bytes            BLOB NOT NULL,
                size             INTEGER NOT NULL,
                created          TEXT NOT NULL,
                modified         TEXT NOT NULL,
                etebase_uid      TEXT,
                etebase_etag     TEXT,
                dirty            INTEGER NOT NULL DEFAULT 1
            );
            CREATE INDEX idx_assets_owning_note ON assets(owning_note_id);
            CREATE INDEX idx_assets_dirty       ON assets(dirty)       WHERE dirty = 1;
            CREATE INDEX idx_assets_etebase_uid ON assets(etebase_uid) WHERE etebase_uid IS NOT NULL;
        "#,
    },
    Migration {
        to: 11,
        // Track when items enter the trash so the retention sweep can age
        // them out. Notes already had `trashed_at` from the soft-delete
        // path (see notes::trash); collections gain the equivalent so the
        // sweep can find direct-child trash items uniformly.
        //
        // Backfill: anything currently reparented under the 'trash'
        // collection got there before this migration without a recorded
        // timestamp. `modified` is the best guess we have — it's the
        // moment the parent move was persisted, which is correct for
        // every reparent except later in-place edits (rare for trash).
        //
        // The new column also unlocks a sync-side improvement later:
        // collection moves into trash can carry `trashed_at` across
        // devices the same way notes already do. Not wired into the
        // payload yet — that's a future slice.
        sql: r#"
            ALTER TABLE collections ADD COLUMN trashed_at TEXT;
            CREATE INDEX idx_collections_trashed ON collections(trashed_at);

            UPDATE collections
               SET trashed_at = modified
             WHERE parent_collection_id = 'trash'
               AND trashed_at IS NULL;

            UPDATE notes
               SET trashed_at = modified
             WHERE parent_collection_id = 'trash'
               AND trashed_at IS NULL;
        "#,
    },
    Migration {
        to: 12,
        // Reusable signature library, synced cross-device. Signatures used
        // to live in browser localStorage (per-origin, per-device); this
        // table gives them the same dirty / etebase_uid / etebase_etag sync
        // model as `assets` so the existing engine pushes/pulls them as
        // per-signature items in a new `mindstream.signatures` collection.
        //
        //   id        client-generated UUID, stable cross-device identifier.
        //   data      JSON blob: { width, height, strokes[] } — the drawn
        //             signature geometry. Kept as opaque TEXT so the schema
        //             doesn't have to track the stroke shape (owned by the
        //             frontend's PdfSignatureSnapshot type).
        //
        // Unlike assets there's no owning_note_id — signatures are
        // user-global, so no FK and no apply-ordering race on pull.
        sql: r#"
            CREATE TABLE signatures (
                id            TEXT PRIMARY KEY,
                data          TEXT NOT NULL,
                created       TEXT NOT NULL,
                modified      TEXT NOT NULL,
                etebase_uid   TEXT,
                etebase_etag  TEXT,
                dirty         INTEGER NOT NULL DEFAULT 1
            );
            CREATE INDEX idx_signatures_dirty       ON signatures(dirty)       WHERE dirty = 1;
            CREATE INDEX idx_signatures_etebase_uid ON signatures(etebase_uid) WHERE etebase_uid IS NOT NULL;
        "#,
    },
    Migration {
        to: 13,
        // Cached, searchable plain text for PDF notes. A PDF note's bytes are
        // immutable (editing means creating a new note), so the extracted text
        // is derived data that never needs invalidating — we compute it once
        // (frontend pdf.js) and store it here so the cross-note search can hit
        // PDF content the same way it hits a markdown body.
        //
        // NULL  = not yet indexed (drives the background backfill sweep).
        // ''    = indexed but empty (e.g. a scanned/image-only PDF).
        //
        // Deliberately LOCAL/derived: it is NOT part of the note sync payload
        // (see NotePayload in sync/mod.rs). Every device reproduces it from the
        // PDF bytes it already syncs, so populating it never dirties the note
        // and never triggers a push.
        sql: r#"
            ALTER TABLE notes ADD COLUMN pdf_text TEXT;
        "#,
    },
    Migration {
        to: 14,
        // Local, automatic note edit history (see src/history/mod.rs). Each
        // row is a point-in-time snapshot of a note's rendered markdown,
        // DEFLATE-compressed. Deliberately LOCAL/derived: no etebase columns,
        // never synced — every device keeps its own timeline, and a *restore*
        // converges across devices because it's applied as a normal CRDT edit
        // (not by replaying an old yrs_state, which would be a no-op).
        //
        //   action       why this version exists: 'created' | 'edited' |
        //                'reverted' (room for 'imported' | 'manual' later).
        //   label        reserved for future user-named bookmarks/tags.
        //   ref_version_id / ref_created
        //                for a 'reverted' version, the restore target's id and
        //                timestamp; the timestamp is denormalised so the
        //                "Reverted to {date}" label still renders after the
        //                target itself ages out of retention.
        //   words_added / words_removed
        //                magnitude vs the previous snapshot (computed at
        //                capture with `similar`), for the "+N / −M words" label.
        //   body         DEFLATE-compressed UTF-8 markdown snapshot.
        //   size         uncompressed markdown byte length (for stats/quota).
        //
        // `yrs_state` snapshots for non-markdown kinds are a future migration;
        // markdown is canonical content here (payload schema v2 `body`).
        sql: r#"
            CREATE TABLE note_versions (
                id             TEXT PRIMARY KEY,
                note_id        TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                created        TEXT NOT NULL,
                note_kind      TEXT NOT NULL,
                action         TEXT NOT NULL DEFAULT 'edited',
                label          TEXT,
                ref_version_id TEXT,
                ref_created    TEXT,
                words_added    INTEGER NOT NULL DEFAULT 0,
                words_removed  INTEGER NOT NULL DEFAULT 0,
                body           BLOB NOT NULL,
                size           INTEGER NOT NULL
            );
            CREATE INDEX idx_note_versions_note ON note_versions(note_id, created DESC);
        "#,
    },
    Migration {
        to: 15,
        // Fallback "tokens" magnitude for note versions: the count of
        // non-whitespace characters added/removed vs the previous snapshot.
        // Edits that change no words (formatting, punctuation, code/URL/HTML)
        // still get an informative figure; whitespace-only edits leave these 0
        // and the UI shows a qualitative label instead. See content_stats.rs.
        sql: r#"
            ALTER TABLE note_versions ADD COLUMN tokens_added   INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE note_versions ADD COLUMN tokens_removed INTEGER NOT NULL DEFAULT 0;
        "#,
    },
    Migration {
        to: 16,
        // CRDT-backed note tags. The existing note_tags table remains the
        // query/index-friendly projection used by list/search/export; this
        // blob is the mergeable source that crosses the sync payload.
        //
        // Backfilled lazily from note_tags on the next local tag edit or sync
        // apply so migration stays cheap even for large vaults.
        sql: r#"
            ALTER TABLE notes ADD COLUMN tags_state BLOB;
        "#,
    },
    Migration {
        to: 17,
        // Local projection of collection sharing state. Etebase sharing
        // operates on remote Collections, while Mindstream folders are local
        // rows that currently sync as Items inside a single folders
        // Collection. These fields give the UI a stable place to render
        // "shared with me" roots and "shared by me" indicators while the
        // sync layer grows true per-folder remote-collection support.
        sql: r#"
            ALTER TABLE collections ADD COLUMN share_id TEXT;
            ALTER TABLE collections ADD COLUMN shared_role TEXT;
            ALTER TABLE collections ADD COLUMN shared_owner TEXT;
            ALTER TABLE collections ADD COLUMN shared_by_me INTEGER NOT NULL DEFAULT 0;

            CREATE INDEX idx_collections_share_id ON collections(share_id) WHERE share_id IS NOT NULL;
            CREATE INDEX idx_collections_shared_role ON collections(shared_role) WHERE shared_role IS NOT NULL;
            CREATE INDEX idx_collections_shared_by_me ON collections(shared_by_me) WHERE shared_by_me = 1;
        "#,
    },
    Migration {
        to: 18,
        // Share-scope tag for manifest-backed collection sharing. Every folder,
        // note and asset row belonging to a shared scope carries the scope's
        // `share_scope_id` (matching the manifest's field). NULL = private/
        // vault-local, which is every existing row.
        //
        // The seam the sync layer routes on: a row with a non-NULL
        // `share_scope_id` pushes into that scope's dedicated folders/notes/
        // assets Etebase collection instead of the single vault-wide one. The
        // routing itself is a later slice; this migration only adds the column
        // so outgoing-share creation can stamp the shared subtree up front.
        sql: r#"
            ALTER TABLE collections ADD COLUMN share_scope_id TEXT;
            ALTER TABLE notes       ADD COLUMN share_scope_id TEXT;
            ALTER TABLE assets      ADD COLUMN share_scope_id TEXT;

            CREATE INDEX idx_collections_share_scope ON collections(share_scope_id) WHERE share_scope_id IS NOT NULL;
            CREATE INDEX idx_notes_share_scope       ON notes(share_scope_id)       WHERE share_scope_id IS NOT NULL;
            CREATE INDEX idx_assets_share_scope      ON assets(share_scope_id)      WHERE share_scope_id IS NOT NULL;
        "#,
    },
    Migration {
        to: 19,
        // Route a queued server-side delete to the right Etebase collection.
        // A tombstone for a row that belonged to a shared scope must be
        // applied against that scope's collection, not the vault-wide one, so
        // we record the row's `share_scope_id` (NULL = vault-wide, which is
        // every existing tombstone). See sync::queue_tombstone / drain_tombstones.
        sql: r#"
            ALTER TABLE tombstones ADD COLUMN share_scope_id TEXT;
        "#,
    },
    Migration {
        to: 20,
        // Bounded reconcile window for the vault singleton collections.
        //
        // Two brand-new devices on the same account auto-sync concurrently
        // on first launch. Both hit `ensure_collection`'s create path before
        // either has published, so each mints its OWN random-uid Etebase
        // collection for the same singleton (notes/folders/assets/signatures)
        // — a permanent split-brain the cache-first fast path can never
        // reconcile, because neither device ever re-lists.
        //
        // `reconcile_passes_left` arms a short window during which each sync
        // lists the account's collections of that type and converges on the
        // lexicographically-smallest live uid (a deterministic winner every
        // device agrees on), migrating its rows off any loser. The counter
        // decrements on a stable pass and re-arms on create/migrate, so once
        // devices agree for a few consecutive syncs we disarm and revert to
        // the cheap cache fast path. Default 3 covers the setup window for
        // rows that predate this migration.
        sql: r#"
            ALTER TABLE sync_state ADD COLUMN reconcile_passes_left INTEGER NOT NULL DEFAULT 3;
        "#,
    },
    Migration {
        to: 21,
        // Per-profile plugin registry (see src/plugins/mod.rs). The DB is
        // profile-local, so this table is naturally scoped to one vault.
        //
        // The frontend owns each plugin's manifest + contributions; this table
        // is the durable record of install/enable state and the integrity
        // seam:
        //   accepted_hash        canonical manifest checksum the user (or, for
        //                        bundled first-party plugins, the app) accepted.
        //                        A mismatch on the next load of an *installed*
        //                        plugin disables it pending re-approval.
        //   granted_permissions  JSON array of the permissions granted at
        //                        install/approval time.
        //   source               'builtin' (ships in the app bundle, trusted)
        //                        or 'installed' (third-party, subject to the
        //                        hash-change re-approval gate).
        //   last_load_error      why the plugin isn't contributing, if anything
        //                        (bad manifest, hash mismatch); surfaced in the
        //                        plugin settings UI.
        sql: r#"
            CREATE TABLE plugins (
                id                  TEXT PRIMARY KEY,
                version             TEXT NOT NULL,
                enabled             INTEGER NOT NULL DEFAULT 1,
                source              TEXT NOT NULL DEFAULT 'installed',
                source_path         TEXT,
                accepted_hash       TEXT NOT NULL,
                granted_permissions TEXT NOT NULL DEFAULT '[]',
                last_load_error     TEXT,
                installed_at        TEXT NOT NULL,
                updated_at          TEXT NOT NULL
            );
            CREATE INDEX idx_plugins_enabled ON plugins(enabled) WHERE enabled = 1;
        "#,
    },
    Migration {
        to: 22,
        // Plugin signature state (see src/plugins/signing.rs).
        //   signer            SHA-256 fingerprint of the accepted signer's
        //                     Ed25519 public key, pinned on approval. Only an
        //                     update signed by the SAME key auto-approves; a
        //                     signer change is treated as untrusted. NULL for
        //                     unsigned plugins.
        //   signature_status  last observed verification result of the on-disk
        //                     signature: 'unsigned' | 'valid' | 'invalid'. Info
        //                     for the management UI; refreshed on every discover.
        sql: r#"
            ALTER TABLE plugins ADD COLUMN signer TEXT;
            ALTER TABLE plugins ADD COLUMN signature_status TEXT NOT NULL DEFAULT 'unsigned';
        "#,
    },
    Migration {
        to: 23,
        // Words the user has personally accepted, checked before anything
        // reaches the dictionary engine (see src/spellcheck).
        //
        // Lives in the DB rather than in settings because settings are held
        // in the WebView's localStorage: device-local, and wiped by a
        // session reload. A personal dictionary the user has to rebuild
        // after every reload is worse than not having one.
        //
        // `word_folded` is the lowercase form and carries the uniqueness
        // constraint, so adding "Mindstream" after "mindstream" is a no-op
        // rather than a second row that can never be matched separately.
        sql: r#"
            CREATE TABLE custom_dictionary (
                word        TEXT NOT NULL,
                word_folded TEXT NOT NULL PRIMARY KEY,
                created     TEXT NOT NULL
            );
        "#,
    },
    Migration {
        to: 24,
        // Settings contributed by plugins (see src/plugins/settings.rs).
        //
        // Here rather than in the settings store for the same reason as the
        // custom dictionary above — settings live in the WebView's
        // localStorage — plus one specific to plugins: a scripted plugin
        // receives its settings as `ctx.settings`, and while those sat in
        // localStorage the frontend had to assemble the script context and
        // hand it down. That made a UI action the only thing that could ever
        // invoke a plugin, because nothing else could build the argument.
        //
        // `value` is JSON text, so a setting keeps its type on the way through
        // instead of everything arriving back as a string.
        sql: r#"
            CREATE TABLE plugin_settings (
                plugin_id  TEXT NOT NULL,
                key        TEXT NOT NULL,
                value      TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (plugin_id, key)
            );
        "#,
    },
    Migration {
        to: 25,
        sql: r#"
            UPDATE notes SET parent_collection_id = 'trash', dirty = 1
            WHERE trashed_at IS NOT NULL AND parent_collection_id IS NOT 'trash';

            CREATE VIEW active_notes AS
            WITH RECURSIVE trashed_folders(id) AS (
                SELECT id FROM collections WHERE id = 'trash' OR trashed_at IS NOT NULL
                UNION
                SELECT c.id FROM collections c JOIN trashed_folders t ON c.parent_collection_id = t.id
            )
            SELECT n.* FROM notes n
            WHERE n.trashed_at IS NULL
              AND NOT EXISTS (SELECT 1 FROM trashed_folders t WHERE t.id = n.parent_collection_id);

            CREATE VIRTUAL TABLE note_search USING fts5(
                title, body, tags, tokenize='trigram'
            );
            INSERT INTO note_search(rowid, title, body, tags)
            SELECT n.rowid, n.title,
                   CASE WHEN n.note_kind = 'pdf' THEN COALESCE(n.pdf_text, '') ELSE n.body END,
                   COALESCE((SELECT group_concat(tag, ' ') FROM note_tags WHERE note_id = n.id), '')
            FROM notes n;
            CREATE TRIGGER note_search_insert AFTER INSERT ON notes BEGIN
                INSERT INTO note_search(rowid, title, body, tags)
                VALUES (new.rowid, new.title, CASE WHEN new.note_kind = 'pdf' THEN COALESCE(new.pdf_text, '') ELSE new.body END, '');
            END;
            CREATE TRIGGER note_search_delete AFTER DELETE ON notes BEGIN
                DELETE FROM note_search WHERE rowid = old.rowid;
            END;
            CREATE TRIGGER note_search_update AFTER UPDATE OF title, body, pdf_text, note_kind ON notes BEGIN
                UPDATE note_search SET title = new.title,
                    body = CASE WHEN new.note_kind = 'pdf' THEN COALESCE(new.pdf_text, '') ELSE new.body END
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
        "#,
    },
    Migration {
        to: 26,
        // Attachments become content-addressed and reference-counted.
        //
        // Before this migration an asset's lifetime was tied to exactly one
        // note: `owning_note_id` was NOT NULL ... ON DELETE CASCADE, and
        // `purge_unreferenced_markdown_assets` only looked for
        // `asset:mindstream/<id>` inside the *owning* note's body and
        // history. An asset referenced from any OTHER note was therefore
        // invisible to that scan — purge the owner and the cascade took the
        // blob with it, silently breaking the second note's image. Copying a
        // note that contains an image reaches this today.
        //
        // Two changes fix it:
        //
        //   asset_refs      the authoritative "which notes reference this
        //                   asset" set, many-to-many. Deletion is now driven
        //                   by this being empty, not by one FK.
        //
        //   content_hash    sha256 of `bytes`, so re-uploading identical
        //                   content reuses the existing row instead of
        //                   storing a second copy. Backfilled in Rust right
        //                   after this migration (see backfill_content_hashes)
        //                   because SQLite has no hashing function.
        //
        // `owning_note_id` survives as a nullable *creator anchor*: it is
        // still on the sync wire (AssetPayload in src/sync/payloads.rs), so
        // it cannot be dropped, but ON DELETE SET NULL means it no longer
        // decides when the blob dies.
        //
        // idx_assets_scope_hash is deliberately NOT UNIQUE. Existing vaults
        // already hold duplicate blobs, and collapsing them here would mean
        // rewriting the asset URLs embedded in note bodies from inside a
        // migration. Dedup applies to new writes; the duplicates already on
        // disk stay addressable.
        //
        // The dedup lookup is keyed on (share_scope_id, content_hash), never
        // on the hash alone: matching globally would let a vault-local asset
        // be reused inside a shared collection and pushed to that scope's
        // recipients, which crosses an E2EE boundary.
        sql: r#"
            CREATE TABLE assets_v2 (
                id               TEXT PRIMARY KEY,
                owning_note_id   TEXT REFERENCES notes(id) ON DELETE SET NULL,
                mime_type        TEXT NOT NULL,
                bytes            BLOB NOT NULL,
                size             INTEGER NOT NULL,
                created          TEXT NOT NULL,
                modified         TEXT NOT NULL,
                etebase_uid      TEXT,
                etebase_etag     TEXT,
                dirty            INTEGER NOT NULL DEFAULT 1,
                share_scope_id   TEXT,
                content_hash     TEXT
            );
            INSERT INTO assets_v2(id, owning_note_id, mime_type, bytes, size,
                                  created, modified, etebase_uid, etebase_etag,
                                  dirty, share_scope_id, content_hash)
                SELECT a.id,
                       CASE WHEN n.id IS NULL THEN NULL ELSE a.owning_note_id END,
                       a.mime_type, a.bytes, a.size, a.created, a.modified,
                       a.etebase_uid, a.etebase_etag, a.dirty, a.share_scope_id,
                       NULL
                FROM assets a
                LEFT JOIN notes n ON n.id = a.owning_note_id;
            DROP TABLE assets;
            ALTER TABLE assets_v2 RENAME TO assets;

            CREATE INDEX idx_assets_owning_note ON assets(owning_note_id);
            CREATE INDEX idx_assets_dirty       ON assets(dirty)       WHERE dirty = 1;
            CREATE INDEX idx_assets_etebase_uid ON assets(etebase_uid) WHERE etebase_uid IS NOT NULL;
            CREATE INDEX idx_assets_share_scope ON assets(share_scope_id) WHERE share_scope_id IS NOT NULL;
            CREATE INDEX idx_assets_scope_hash  ON assets(share_scope_id, content_hash);
            -- Lets the post-migration backfill probe for remaining work with
            -- an index hit instead of a table scan on every app start.
            CREATE INDEX idx_assets_unhashed    ON assets(id) WHERE content_hash IS NULL;

            CREATE TABLE asset_refs (
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                note_id  TEXT NOT NULL REFERENCES notes(id)  ON DELETE CASCADE,
                PRIMARY KEY (asset_id, note_id)
            );
            CREATE INDEX idx_asset_refs_note ON asset_refs(note_id);

            INSERT INTO asset_refs(asset_id, note_id)
                SELECT id, owning_note_id FROM assets WHERE owning_note_id IS NOT NULL;

            -- An editor opened before a scope move can still save the old id.
            -- Keep redirects after the original asset is purged; the destination
            -- and note FKs clean them up when they are no longer usable.
            CREATE TABLE asset_id_remaps (
                note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                old_asset_id TEXT NOT NULL,
                new_asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                PRIMARY KEY (note_id, old_asset_id)
            );
            CREATE INDEX idx_asset_id_remaps_target ON asset_id_remaps(new_asset_id);
        "#,
    },
    Migration {
        to: 27,
        // The vault becomes one collection on the server.
        //
        // It used to be four, one per kind of item, and every synced row
        // here carries the uid of an item in one of them. Those uids mean
        // nothing in the new collection, so they go, and so do the cursors
        // and the queued deletions that went with the old four. Every vault
        // row is marked for upload instead. The next sync pulls first, which
        // re-attaches a row to its item where another device has already
        // moved it over, and pushes what is left. It is what signing out
        // and in again does, without the signing out.
        //
        // Rows of a shared folder are left alone. They sync with the
        // collections of their share, which this does not change.
        sql: r#"
            DELETE FROM sync_state
             WHERE kind IN ('notes', 'folders', 'assets', 'signatures');
            DELETE FROM tombstones WHERE share_scope_id IS NULL;
            UPDATE notes
               SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1
             WHERE share_scope_id IS NULL;
            UPDATE collections
               SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1
             WHERE share_scope_id IS NULL AND id != 'trash';
            UPDATE assets
               SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1
             WHERE share_scope_id IS NULL;
            UPDATE signatures
               SET etebase_uid = NULL, etebase_etag = NULL, dirty = 1;
        "#,
    },
    Migration {
        to: 28,
        // A shared folder becomes one collection on the server.
        //
        // It used to be four, found through a manifest, and a row of a
        // shared folder here is tagged with the id that manifest gave the
        // share. Nothing reads those four any more, so no share made before
        // this can sync. A folder this account shared goes back to being
        // its own: its rows lose the tag and are marked for upload to the
        // vault, as v27 did for the rest of the vault, and its owner can
        // share it again. Every cursor and queued deletion of an old share
        // goes, since the collections they belong to are no longer synced.
        //
        // A folder someone else shared is left for the first sync, which
        // finds that the server lists no such share for this account and
        // removes it, the same as when a share is withdrawn. That needs no
        // SQL here, and it cannot run before the device has reached the
        // server and heard that for itself.
        sql: r#"
            CREATE TEMP TABLE owned_shares AS
                SELECT DISTINCT share_scope_id AS scope
                  FROM collections
                 WHERE share_scope_id IS NOT NULL AND COALESCE(shared_by_me, 0) = 1;
            UPDATE notes
               SET share_scope_id = NULL, etebase_uid = NULL, etebase_etag = NULL, dirty = 1
             WHERE share_scope_id IN (SELECT scope FROM owned_shares);
            UPDATE assets
               SET share_scope_id = NULL, etebase_uid = NULL, etebase_etag = NULL, dirty = 1
             WHERE share_scope_id IN (SELECT scope FROM owned_shares);
            UPDATE collections
               SET share_scope_id = NULL, etebase_uid = NULL, etebase_etag = NULL, dirty = 1,
                   share_id = NULL, shared_role = NULL, shared_owner = NULL, shared_by_me = 0
             WHERE share_scope_id IN (SELECT scope FROM owned_shares);
            DROP TABLE owned_shares;
            DELETE FROM tombstones WHERE share_scope_id IS NOT NULL;
            DELETE FROM sync_state WHERE kind LIKE 'scope-%';
        "#,
    },
    Migration {
        to: 29,
        // A row a space has let go of.
        //
        // When the server deletes a row's item and this device still holds
        // edits to the row, the row is kept without an item. That is the
        // one state in which another space may take the row over: it is
        // what a note moving into a shared folder looks like from a second
        // device. `released` marks it, so that a row which merely has no
        // item yet, because it is new or waits to be uploaded, cannot be
        // taken over by an item in somebody's shared folder that happens to
        // carry its id. See `sync::claim`.
        sql: r#"
            ALTER TABLE collections ADD COLUMN released INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE notes ADD COLUMN released INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE assets ADD COLUMN released INTEGER NOT NULL DEFAULT 0;
        "#,
    },
    Migration {
        to: 30,
        // The public keys of the people this account shares with.
        //
        // The server hands out every key. The first one seen for a name is
        // kept here, so that a different one later is noticed and held back
        // until the user has looked at it. A name is one person on one
        // server only, so the server is part of what a key is kept for.
        // See `sharing::pins`.
        sql: r#"
            CREATE TABLE IF NOT EXISTS known_keys (
                server     TEXT NOT NULL,
                username   TEXT NOT NULL,
                pubkey     BLOB NOT NULL,
                first_seen TEXT NOT NULL,
                PRIMARY KEY (server, username)
            ) WITHOUT ROWID;
        "#,
    },
    Migration {
        to: 31,
        // The key of each note's live room, sealed under a key that only
        // the signed-in session can derive. See `sync::room_keys`.
        //
        // Migration 7 dropped a column that held these keys in the clear,
        // so that a signed-out device could not enter a room. They are
        // back for the requests they save on every note that is opened,
        // and sealed so that the same holds: signing out deletes what
        // opens them. A table of its own, so that a backup can leave it
        // out and no query for notes carries it.
        sql: r#"
            CREATE TABLE IF NOT EXISTS room_keys (
                note_id TEXT PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
                sealed  BLOB NOT NULL
            ) WITHOUT ROWID;
        "#,
    },
    Migration {
        to: 32,
        // Local receipts must commit with imported rows and survive restores.
        // They contain no browser values and are never synced to an account.
        sql: r#"
            CREATE TABLE IF NOT EXISTS local_migrations (
                id TEXT PRIMARY KEY,
                completed TEXT NOT NULL,
                source_hash TEXT NOT NULL
            );
        "#,
    },
    Migration {
        to: 33,
        sql: r#"
            CREATE TABLE IF NOT EXISTS plugin_installations (
                plugin_id TEXT PRIMARY KEY,
                generation TEXT NOT NULL
            );
        "#,
    },
    Migration {
        to: 34,
        sql: r#"
            ALTER TABLE notes ADD COLUMN pdf_text_signature TEXT;
            CREATE TABLE pdf_page_text (
                asset_id TEXT NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
                page_index INTEGER NOT NULL,
                extraction_version INTEGER NOT NULL DEFAULT 1,
                text TEXT NOT NULL,
                PRIMARY KEY (asset_id, page_index, extraction_version)
            );
            DROP TRIGGER note_search_insert;
            DROP TRIGGER note_search_update;
            CREATE TRIGGER note_search_insert AFTER INSERT ON notes BEGIN
                INSERT INTO note_search(rowid, title, body, tags)
                VALUES (new.rowid, new.title, CASE WHEN new.note_kind IN ('pdf', 'ink') THEN COALESCE(new.pdf_text, '') ELSE new.body END, '');
            END;
            CREATE TRIGGER note_search_update AFTER UPDATE OF title, body, pdf_text, note_kind ON notes BEGIN
                UPDATE note_search SET title = new.title,
                    body = CASE WHEN new.note_kind IN ('pdf', 'ink') THEN COALESCE(new.pdf_text, '') ELSE new.body END
                WHERE rowid = new.rowid;
            END;
            UPDATE note_search SET body = COALESCE((SELECT notes.pdf_text FROM notes WHERE notes.rowid = note_search.rowid), '')
                WHERE rowid IN (SELECT rowid FROM notes WHERE note_kind IN ('pdf', 'ink'));
        "#,
    },
    Migration {
        to: 35,
        // The folder a note or folder was in when it went to the trash, so
        // that restoring it puts it back there. NULL for the vault root.
        //
        // Triggers fill it, so that every way into the trash records it: a
        // single move, a batch, the trash command, and a pull that carries
        // another device's delete. It stays on this device. Rows already in
        // the trash have none and are restored to the root, as before.
        sql: r#"
            ALTER TABLE notes ADD COLUMN trashed_from TEXT;
            ALTER TABLE collections ADD COLUMN trashed_from TEXT;
            CREATE TRIGGER note_trashed_from AFTER UPDATE OF parent_collection_id ON notes
                WHEN new.parent_collection_id = 'trash'
                 AND old.parent_collection_id IS NOT 'trash'
            BEGIN
                UPDATE notes SET trashed_from = old.parent_collection_id WHERE id = new.id;
            END;
            CREATE TRIGGER collection_trashed_from AFTER UPDATE OF parent_collection_id ON collections
                WHEN new.parent_collection_id = 'trash'
                 AND old.parent_collection_id IS NOT 'trash'
            BEGIN
                UPDATE collections SET trashed_from = old.parent_collection_id WHERE id = new.id;
            END;
        "#,
    },
    Migration {
        to: 36,
        // Every column a note summary reads, in listing order. Without it,
        // listing the tree walks each note's body and CRDT state to reach
        // the columns stored after them, so opening a large vault read the
        // whole notes table. It replaces idx_notes_parent, its prefix.
        sql: r#"
            CREATE INDEX idx_notes_summary ON notes(
                parent_collection_id, position, title, id, created, modified,
                trashed_at, favourite, etebase_uid, note_kind
            );
            DROP INDEX idx_notes_parent;
        "#,
    },
    Migration {
        to: 37,
        // What the asset sweep must look at again: notes whose content or
        // history changed or that gained a reference row (an upload the note
        // may never save), and assets that lost one. Triggers
        // catch every write path, sync included; `modified` can't, since a
        // pull stores the sending device's time. The seed makes the first
        // sweep after this upgrade a full one. No INSERT OR IGNORE: inside a
        // trigger, the firing statement's conflict policy (an upsert's
        // included) replaces it.
        sql: r#"
            CREATE TABLE asset_sweep_notes (note_id TEXT PRIMARY KEY) WITHOUT ROWID;
            CREATE TABLE asset_sweep_assets (asset_id TEXT PRIMARY KEY) WITHOUT ROWID;
            INSERT INTO asset_sweep_notes SELECT id FROM notes WHERE note_kind = 'markdown';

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
        "#,
    },
    Migration {
        to: 38,
        // Plugin note events. Every content write gives the note the next
        // change number and the time it changed, in milliseconds. Triggers
        // set both so that no write path, sync included, can skip them. The
        // number comes from a counter rather than the highest row, which a
        // purge would lower and so hand out again. Existing notes are
        // numbered in row order and count as long settled.
        //
        // A cursor is how far one plugin export has been told about changes,
        // under a hash of the plugin's settings. Its generation changes when
        // it starts over, so a delivery that started before cannot move it.
        sql: r#"
            ALTER TABLE notes ADD COLUMN change_seq INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE notes ADD COLUMN changed_at INTEGER NOT NULL DEFAULT 0;
            UPDATE notes SET change_seq = rowid;
            CREATE INDEX idx_notes_change_seq ON notes(change_seq, note_kind);
            CREATE TABLE note_change_counter (value INTEGER NOT NULL);
            INSERT INTO note_change_counter(value) SELECT COALESCE(MAX(change_seq), 0) FROM notes;
            CREATE TRIGGER note_changed_insert AFTER INSERT ON notes BEGIN
                UPDATE note_change_counter SET value = value + 1;
                UPDATE notes SET
                    change_seq = (SELECT value FROM note_change_counter),
                    changed_at = CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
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
                    changed_at = CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
                WHERE id = new.id;
            END;
            CREATE TABLE plugin_event_cursors (
                plugin_id  TEXT NOT NULL,
                export     TEXT NOT NULL,
                seq        INTEGER NOT NULL,
                generation TEXT NOT NULL,
                settings   TEXT NOT NULL,
                PRIMARY KEY (plugin_id, export)
            );
        "#,
    },
    Migration {
        to: 39,
        // Plugin background jobs and this device's active handwriting
        // recognizer. Neither syncs. One job per dedupe key may wait; a
        // running or failed job with the same key is a separate row.
        // `not_before` is when a retried job may run again, in ms.
        sql: r#"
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
                not_before   INTEGER NOT NULL DEFAULT 0,
                error        TEXT,
                updated_at   INTEGER NOT NULL
            );
            CREATE UNIQUE INDEX idx_plugin_jobs_waiting
                ON plugin_jobs(plugin_id, dedupe_key) WHERE state = 'queued';
            CREATE INDEX idx_plugin_jobs_plugin ON plugin_jobs(plugin_id, state, not_before);
            CREATE TABLE ink_recognizer (
                id        INTEGER PRIMARY KEY CHECK (id = 1),
                plugin_id TEXT NOT NULL
            );
        "#,
    },
    Migration {
        to: 40,
        // The revision of the item this device had merged when it queued the
        // delete, and the row the item belonged to. A delete of any other
        // revision would take content with it that this device never saw.
        sql: r#"
            ALTER TABLE tombstones ADD COLUMN seen_etag TEXT;
            ALTER TABLE tombstones ADD COLUMN row_id TEXT;
        "#,
    },
    Migration {
        to: 41,
        // Where this account last put a note or folder that it moved from
        // one space to another, see `placements`. `moved_at`, `gen`, `depth`,
        // `carried_at` and `nonce` order two records for one row. `deleted`
        // says the move was a delete for good, and `strays`, this device's
        // own, where a move that delete did not know of left the row. `seen_gen`
        // and `lost` are this device's own, like `taken_from`. `taken_from` is this
        // device's own and does not sync: a JSON list of the spaces (null
        // for the vault) that the row may be taken from. `released` on a
        // note gets
        // a second value, for a note that waits one sync before it goes up
        // again; the column needs no change for that.
        sql: r#"
            CREATE TABLE placements (
                id             TEXT PRIMARY KEY,
                share_scope_id TEXT,
                moved_at       INTEGER NOT NULL,
                carried_at     INTEGER NOT NULL DEFAULT 0,
                depth          INTEGER NOT NULL DEFAULT 0,
                gen            INTEGER NOT NULL DEFAULT 0,
                seen_gen       INTEGER NOT NULL DEFAULT 0,
                lost           TEXT NOT NULL DEFAULT '[]',
                deleted        INTEGER NOT NULL DEFAULT 0,
                strays         TEXT NOT NULL DEFAULT '[]',
                nonce          TEXT NOT NULL,
                taken_from     TEXT NOT NULL DEFAULT '[]',
                etebase_uid    TEXT,
                etebase_etag   TEXT,
                dirty          INTEGER NOT NULL DEFAULT 1
            );
            CREATE INDEX idx_placements_dirty ON placements(dirty) WHERE dirty = 1;
            CREATE INDEX idx_placements_etebase_uid ON placements(etebase_uid)
                WHERE etebase_uid IS NOT NULL;
        "#,
    },
];

pub fn run(conn: &mut Connection) -> AppResult<()> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    log::info!("[db] current schema version = {current}");

    // Disable FK enforcement around the migration loop. Some migrations
    // (e.g. v3) rebuild a referenced table; SQLite would otherwise reject
    // the intermediate state. PRAGMA can't run inside a transaction, so
    // we toggle outside the per-migration tx.
    conn.pragma_update(None, "foreign_keys", "OFF")?;

    for m in MIGRATIONS {
        if m.to > current {
            log::info!("[db] applying migration to v{}", m.to);
            let tx = conn.transaction()?;
            tx.execute_batch(m.sql)?;
            tx.pragma_update(None, "user_version", m.to)?;
            tx.commit()?;
        }
    }

    conn.pragma_update(None, "foreign_keys", "ON")?;
    // Surface integrity violations early instead of letting them bite at
    // the next CRUD call.
    check_foreign_keys(conn)?;

    // Migration 26 adds assets.content_hash but can't populate it — SQLite
    // has no hashing function. Do it here, once; the column is only a dedup
    // lookup key, so a row that stays NULL costs storage, never correctness.
    crate::asset_hash::backfill_content_hashes(conn)?;

    Ok(())
}

/// Fail if any row violates a foreign key, naming what broke.
///
/// `PRAGMA foreign_key_check` reports one row per violation. This used to be
/// `conn.execute(...)?`, which does detect them — rusqlite returns
/// `ExecuteReturnedResults` the moment a statement yields a row — but the
/// error that reached the user was the literal "Query returned results when
/// it was expected to not return any", with no table, no rowid and no
/// constraint. A database that failed to open told nobody why.
///
/// Reading the rows costs one query on a schema that is already correct
/// (zero rows) and turns the failure into something actionable.
fn check_foreign_keys(conn: &Connection) -> AppResult<()> {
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
        "database failed its foreign-key check after migration ({} violation(s)): {detail}",
        violations.len()
    )))
}

/// Did this DB just get its first schema applied (i.e. was empty before)?
pub fn was_freshly_created(conn: &Connection) -> AppResult<bool> {
    let coll_count: i64 = conn.query_row("SELECT COUNT(*) FROM collections", [], |r| r.get(0))?;
    let note_count: i64 = conn.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
    Ok(coll_count <= 1 && note_count == 0)
}

/// Insert demo content so the app isn't empty on first launch.
///
/// Seed rows use *deterministic* ids (`seed_work`, `seed_welcome`, …) rather
/// than random uuids. Sync's join key is the app-level row id (embedded in the
/// encrypted payload), so two fresh devices on the same account must seed the
/// same ids or their identical demo content would sync as duplicate rows that
/// no reconcile can collapse. Fixed ids make the seeds merge by id on first
/// sync. Existing installs keep whatever random ids they already seeded.
pub fn seed(conn: &Connection) -> AppResult<()> {
    let now = chrono::Utc::now().to_rfc3339();
    let work_id = "seed_work";
    let personal_id = "seed_personal";
    conn.execute(
        "INSERT INTO collections(id, parent_collection_id, name, position, created, modified)
         VALUES (?1, NULL, ?2, 0, ?3, ?3)",
        params![work_id, "Work", now],
    )?;
    conn.execute(
        "INSERT INTO collections(id, parent_collection_id, name, position, created, modified)
         VALUES (?1, NULL, ?2, 1, ?3, ?3)",
        params![personal_id, "Personal", now],
    )?;

    insert_note(conn, "seed_welcome", "Welcome", WELCOME_BODY, None, 0, &now)?;
    insert_note(
        conn,
        "seed_sprint",
        "Sprint planning",
        "# Sprint planning\n\n## Agenda\n\n1. Carry-over from last sprint\n2. Capacity check\n3. Commit\n",
        Some(work_id),
        0,
        &now,
    )?;
    insert_note(
        conn,
        "seed_ideas",
        "Ideas",
        "# Ideas\n\n- Try a graph view\n- Backlinks panel\n- Daily notes\n",
        Some(personal_id),
        0,
        &now,
    )?;

    Ok(())
}

pub fn insert_note(
    conn: &Connection,
    id: &str,
    title: &str,
    body: &str,
    parent: Option<&str>,
    position: i64,
    now: &str,
) -> AppResult<()> {
    // Give every seeded note a DETERMINISTIC origin yrs_state (v1 Y.Text
    // "body", so payload_schema stays 1 — the column default). Because the
    // bytes are identical on every device, two fresh devices on the same
    // account share one origin op: a CRDT merge collapses the seed text
    // instead of stacking each device's own "insert seed text" into a
    // duplicated body. Later per-device edits still diverge normally (they
    // mint their own client id off the loaded doc) and merge on top of the
    // shared base. See crate::yrs_doc::init_seed_state.
    let yrs_state = crate::yrs_doc::init_seed_state(body);
    conn.execute(
        "INSERT INTO notes(id, parent_collection_id, title, body, position, created, modified, yrs_state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
        params![id, parent, title, body, position, now, yrs_state],
    )?;
    Ok(())
}

const WELCOME_BODY: &str = "# Welcome\n\nThis is a **local-first** note-taking boilerplate built on Tauri v2, SvelteKit\n(SPA mode), Svelte 5 runes, dockview, and Milkdown's Crepe editor.\n\n- The left sidebar is the file tree\n- The right sidebar shows metadata for the active note\n- The middle area is a `dockview` instance — drag tabs to split panes\n\n> Notes now live in a SQLite database under your app data folder.\n";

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

    /// The point of the change: the error has to say what actually broke.
    /// Previously this surfaced as rusqlite's "Query returned results when
    /// it was expected to not return any", which named nothing.
    #[test]
    fn reports_the_offending_table_and_parent() {
        let mut conn = Connection::open_in_memory().unwrap();
        run(&mut conn).unwrap();

        // Insert an orphan behind SQLite's back: enforcement off, so the row
        // lands, exactly like a migration that rebuilds a referenced table
        // and leaves a dangling child.
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        conn.execute(
            "INSERT INTO notes (id, parent_collection_id, title, body, position, created, modified)
             VALUES ('orphan', 'no-such-folder', 'T', '', 0, '2025-01-01', '2025-01-01')",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();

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
mod seed_tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn v25_upgrades_legacy_trash_and_indexes_existing_content() {
        let mut conn = Connection::open_in_memory().unwrap();
        for migration in MIGRATIONS.iter().filter(|m| m.to <= 24) {
            conn.execute_batch(migration.sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 24).unwrap();
        conn.execute_batch(
            "INSERT INTO notes(id, title, body, created, modified, trashed_at, dirty)
            VALUES ('legacy', 'Deleted', 'legacy text', 'old', 'old', 'deleted', 0),
                   ('active', 'Existing', 'indexed content', 'old', 'old', NULL, 0);
            INSERT INTO note_tags(note_id, tag) VALUES ('active', 'backfilled-tag');",
        )
        .unwrap();
        run(&mut conn).unwrap();
        let (parent, dirty): (String, i64) = conn
            .query_row(
                "SELECT parent_collection_id, dirty FROM notes WHERE id = 'legacy'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(parent, "trash");
        assert_eq!(dirty, 1);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM active_notes", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(crate::search::search(&conn, "indexed").unwrap().len(), 1);
        assert_eq!(crate::search::search(&conn, "backfilled").unwrap().len(), 1);
        assert!(crate::search::search(&conn, "legacy").unwrap().is_empty());
        run(&mut conn).unwrap();
    }

    fn seeded_conn() -> Connection {
        let mut conn = Connection::open_in_memory().expect("in-memory db");
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        run(&mut conn).expect("migrations");
        seed(&conn).expect("seed");
        conn
    }

    #[test]
    fn seeded_notes_carry_a_deterministic_origin_yrs_state() {
        let conn = seeded_conn();
        // Every seeded note gets a v1 origin state whose bytes are exactly what
        // init_seed_state(body) produces — i.e. deterministic across devices.
        let mut stmt = conn
            .prepare("SELECT body, yrs_state, payload_schema FROM notes")
            .unwrap();
        let rows: Vec<(String, Option<Vec<u8>>, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(!rows.is_empty(), "seed should insert notes");
        for (body, yrs_state, schema) in rows {
            let state = yrs_state.expect("seeded note has yrs_state");
            assert!(!state.is_empty(), "seeded yrs_state is non-empty");
            // Deterministic: recomputing from the body yields identical bytes.
            assert_eq!(
                state,
                crate::yrs_doc::init_seed_state(&body),
                "seeded yrs_state must equal the deterministic origin"
            );
            // v1 Y.Text "body" doc → the state renders back to the body.
            assert_eq!(crate::yrs_doc::to_markdown(&state), body);
            // Stays on the v1 payload schema (column default).
            assert_eq!(schema, 1);
        }
    }

    #[test]
    fn two_devices_seed_identical_bytes_so_a_merge_keeps_content_once() {
        // Simulate two fresh devices seeding the same account: identical origin
        // bytes mean a CRDT merge is a no-op — the seed content stays single.
        let device_a = seeded_conn();
        let device_b = seeded_conn();

        let welcome = |conn: &Connection| -> Vec<u8> {
            conn.query_row(
                "SELECT yrs_state FROM notes WHERE id = 'seed_welcome'",
                [],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )
            .unwrap()
            .unwrap()
        };
        let a = welcome(&device_a);
        let b = welcome(&device_b);
        assert_eq!(a, b, "two devices seed byte-identical origin state");

        let merged = crate::yrs_doc::merge_remote(&a, &b);
        assert_eq!(
            crate::yrs_doc::to_markdown(&merged),
            crate::yrs_doc::to_markdown(&a),
            "merging two identical seed origins must not duplicate content"
        );
    }
}

#[cfg(test)]
mod asset_refcount_upgrade_tests {
    //! Migration 26 rebuilds `assets`, which existing vaults are full of. The
    //! fresh-database tests elsewhere never exercise that: they migrate an
    //! empty file. These start from a real v24 schema with rows in it.

    use super::*;

    /// Apply migrations up to and including `version`, the way `run` does.
    fn migrate_to(conn: &mut Connection, version: u32) {
        let current: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        for m in MIGRATIONS
            .iter()
            .filter(|m| m.to > current && m.to <= version)
        {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(m.sql).unwrap();
            tx.pragma_update(None, "user_version", m.to).unwrap();
            tx.commit().unwrap();
        }
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    }

    fn v24_vault() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate_to(&mut conn, 24);
        conn.execute_batch(
            "INSERT INTO notes (id, title, body, created, modified)
                 VALUES ('n1', 'Owner', '![a](asset:mindstream/a1)', '2025-01-01', '2025-01-01');
             INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                                 etebase_uid, etebase_etag, dirty, share_scope_id)
                 VALUES ('a1', 'n1', 'image/png', X'01020304', 4, '2025-01-01', '2025-01-02',
                         'remote-uid', 'etag-1', 0, 'scope_x');",
        )
        .unwrap();
        // An asset whose owner is already gone. The v24 cascade should have
        // prevented this, but a damaged or hand-edited file can hold one, and
        // the post-migration foreign-key check refuses to open the database
        // at all if the rebuild carries a dangling reference forward.
        conn.pragma_update(None, "foreign_keys", "OFF").unwrap();
        conn.execute(
            "INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified)
             VALUES ('a_orphan', 'missing-note', 'image/png', X'09', 1, '2025-01-01', '2025-01-01')",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        conn
    }

    #[test]
    fn upgrading_a_main_v25_vault_preserves_search_and_adds_asset_refs() {
        let mut conn = v24_vault();
        migrate_to(&mut conn, 25);
        run(&mut conn).expect("upgrade main v25 to v26");
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM asset_refs WHERE asset_id = 'a1' AND note_id = 'n1'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            conn.query_row("SELECT bytes FROM assets WHERE id = 'a1'", [], |r| r
                .get::<_, Vec<u8>>(0))
                .unwrap(),
            vec![1, 2, 3, 4]
        );
        conn.execute(
            "UPDATE notes SET body = 'searchable upgrade' WHERE id = 'n1'",
            [],
        )
        .unwrap();
        assert_eq!(crate::search::search(&conn, "searchable").unwrap().len(), 1);
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM active_notes WHERE id = 'n1'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        run(&mut conn).expect("reopening the upgraded vault is idempotent");
    }

    #[test]
    fn upgrading_a_v24_vault_preserves_assets_and_backfills_refs_and_hashes() {
        let mut conn = v24_vault();

        run(&mut conn).expect("upgrade to v26 opens cleanly");

        let version: u32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert!(version >= 26);

        // Every column the sync engine relies on survives the rebuild.
        struct Row {
            owner: Option<String>,
            uid: Option<String>,
            etag: Option<String>,
            dirty: i64,
            scope: Option<String>,
            bytes: Vec<u8>,
            hash: Option<String>,
        }
        let row = conn
            .query_row(
                "SELECT owning_note_id, etebase_uid, etebase_etag, dirty, share_scope_id,
                        bytes, content_hash
                 FROM assets WHERE id = 'a1'",
                [],
                |r| {
                    Ok(Row {
                        owner: r.get(0)?,
                        uid: r.get(1)?,
                        etag: r.get(2)?,
                        dirty: r.get(3)?,
                        scope: r.get(4)?,
                        bytes: r.get(5)?,
                        hash: r.get(6)?,
                    })
                },
            )
            .unwrap();
        assert_eq!(row.owner.as_deref(), Some("n1"));
        assert_eq!(row.uid.as_deref(), Some("remote-uid"));
        assert_eq!(row.etag.as_deref(), Some("etag-1"));
        assert_eq!(row.dirty, 0, "an already-synced asset must not re-push");
        assert_eq!(row.scope.as_deref(), Some("scope_x"));
        assert_eq!(row.bytes, vec![1, 2, 3, 4]);
        assert_eq!(
            row.hash.as_deref(),
            Some(crate::asset_hash::content_hash(&[1, 2, 3, 4]).as_str()),
            "the Rust backfill runs straight after the SQL migration"
        );

        // The owner becomes the first reference.
        let refs: Vec<String> = conn
            .prepare("SELECT note_id FROM asset_refs WHERE asset_id = 'a1'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(refs, vec!["n1".to_string()]);
    }

    /// A vault as a device has it after syncing with the four collections of
    /// old: everything clean and attached, a deletion waiting, and a folder
    /// shared with it besides.
    fn v26_synced_vault() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate_to(&mut conn, 26);
        conn.execute_batch(
            "INSERT INTO sync_state (kind, etebase_collection_uid, stoken, reconcile_passes_left)
                 VALUES ('notes', 'col_notes', 'st_n', 0), ('folders', 'col_folders', 'st_f', 0),
                        ('assets', 'col_assets', 'st_a', 0), ('signatures', 'col_sigs', 'st_s', 0),
                        ('scope-notes:scope_x', NULL, 'st_scope', 0);
             INSERT INTO collections (id, name, position, created, modified,
                                      etebase_uid, etebase_etag, dirty)
                 VALUES ('f1', 'Mine', 0, 't', 't', 'item_f1', 'etag_f1', 0);
             INSERT INTO collections (id, name, position, created, modified,
                                      etebase_uid, etebase_etag, dirty, share_scope_id)
                 VALUES ('f2', 'Theirs', 1, 't', 't', 'item_f2', 'etag_f2', 0, 'scope_x');
             INSERT INTO notes (id, title, body, created, modified,
                                etebase_uid, etebase_etag, dirty)
                 VALUES ('n1', 'Mine', '', 't', 't', 'item_n1', 'etag_n1', 0);
             INSERT INTO notes (id, title, body, created, modified,
                                etebase_uid, etebase_etag, dirty, share_scope_id)
                 VALUES ('n2', 'Theirs', '', 't', 't', 'item_n2', 'etag_n2', 0, 'scope_x');
             INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                                 etebase_uid, etebase_etag, dirty)
                 VALUES ('a1', 'n1', 'image/png', X'01', 1, 't', 't', 'item_a1', 'etag_a1', 0);
             INSERT INTO signatures (id, data, created, modified, etebase_uid, etebase_etag, dirty)
                 VALUES ('s1', 'x', 't', 't', 'item_s1', 'etag_s1', 0);
             INSERT INTO tombstones (kind, etebase_uid, queued_at)
                 VALUES ('note', 'item_gone', 't');
             INSERT INTO tombstones (kind, etebase_uid, queued_at, share_scope_id)
                 VALUES ('note', 'item_gone_shared', 't', 'scope_x');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn v27_detaches_the_vault_from_its_old_collections_and_queues_it_for_upload() {
        let mut conn = v26_synced_vault();

        migrate_to(&mut conn, 27);

        let attached = |table: &str, id: &str| -> (Option<String>, Option<String>, i64) {
            conn.query_row(
                &format!("SELECT etebase_uid, etebase_etag, dirty FROM {table} WHERE id = ?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };
        for (table, id) in [
            ("collections", "f1"),
            ("notes", "n1"),
            ("assets", "a1"),
            ("signatures", "s1"),
        ] {
            assert_eq!(attached(table, id), (None, None, 1), "{table} {id}");
        }
        // The built-in trash folder is local and never uploaded.
        assert_eq!(attached("collections", "trash").2, 0);

        // A shared folder's rows keep the items of their share.
        assert_eq!(
            attached("collections", "f2"),
            (Some("item_f2".into()), Some("etag_f2".into()), 0)
        );
        assert_eq!(
            attached("notes", "n2"),
            (Some("item_n2".into()), Some("etag_n2".into()), 0)
        );

        let kinds: Vec<String> = conn
            .prepare("SELECT kind FROM sync_state ORDER BY kind")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(kinds, vec!["scope-notes:scope_x".to_string()]);

        let waiting: Vec<String> = conn
            .prepare("SELECT etebase_uid FROM tombstones")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(waiting, vec!["item_gone_shared".to_string()]);
    }

    /// A device with a folder it shared and a folder shared with it, both
    /// from when a share was four collections.
    fn v27_with_old_shares() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate_to(&mut conn, 27);
        conn.execute_batch(
            "INSERT INTO sync_state (kind, etebase_collection_uid, stoken, reconcile_passes_left)
                 VALUES ('vault', 'col_vault', 'st_v', 0),
                        ('scope-folders:scope_mine', NULL, 'st_1', 0),
                        ('scope-notes:scope_mine', NULL, 'st_2', 0),
                        ('scope-assets:scope_theirs', NULL, 'st_3', 0),
                        ('scope-collab-epoch:scope_mine', NULL, '4', 0);
             INSERT INTO collections (id, name, position, created, modified,
                                      etebase_uid, etebase_etag, dirty)
                 VALUES ('f_own', 'Private', 0, 't', 't', 'item_f_own', 'etag', 0);
             INSERT INTO collections (id, name, position, created, modified,
                                      etebase_uid, etebase_etag, dirty, share_scope_id,
                                      share_id, shared_role, shared_owner, shared_by_me)
                 VALUES ('f_mine', 'Shared by me', 1, 't', 't', 'item_f_mine', 'etag', 0,
                         'scope_mine', 'col_folders_mine', 'admin', 'me', 1);
             INSERT INTO collections (id, parent_collection_id, name, position, created,
                                      modified, etebase_uid, etebase_etag, dirty, share_scope_id)
                 VALUES ('f_mine_sub', 'f_mine', 'Inside', 0, 't', 't', 'item_f_sub', 'etag', 0,
                         'scope_mine');
             INSERT INTO collections (id, name, position, created, modified,
                                      etebase_uid, etebase_etag, dirty, share_scope_id,
                                      share_id, shared_role, shared_owner, shared_by_me)
                 VALUES ('f_theirs', 'Shared with me', 2, 't', 't', 'item_f_theirs', 'etag', 0,
                         'scope_theirs', 'col_folders_theirs', 'read_write', 'them', 0);
             INSERT INTO notes (id, parent_collection_id, title, body, created, modified,
                                etebase_uid, etebase_etag, dirty)
                 VALUES ('n_own', 'f_own', 'Private', '', 't', 't', 'item_n_own', 'etag', 0);
             INSERT INTO notes (id, parent_collection_id, title, body, created, modified,
                                etebase_uid, etebase_etag, dirty, share_scope_id)
                 VALUES ('n_mine', 'f_mine_sub', 'Mine', '', 't', 't', 'item_n_mine', 'etag', 0,
                         'scope_mine'),
                        ('n_theirs', 'f_theirs', 'Theirs', '', 't', 't', 'item_n_theirs', 'etag',
                         0, 'scope_theirs');
             INSERT INTO assets (id, owning_note_id, mime_type, bytes, size, created, modified,
                                 etebase_uid, etebase_etag, dirty, share_scope_id)
                 VALUES ('a_mine', 'n_mine', 'image/png', X'01', 1, 't', 't', 'item_a_mine',
                         'etag', 0, 'scope_mine');
             INSERT INTO tombstones (kind, etebase_uid, queued_at, share_scope_id)
                 VALUES ('note', 'item_gone', 't', NULL),
                        ('note', 'item_gone_mine', 't', 'scope_mine'),
                        ('note', 'item_gone_theirs', 't', 'scope_theirs');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn v28_takes_a_folder_the_account_shared_back_into_the_vault() {
        let mut conn = v27_with_old_shares();

        run(&mut conn).unwrap();

        let row = |table: &str, id: &str| -> (Option<String>, Option<String>, i64) {
            conn.query_row(
                &format!("SELECT share_scope_id, etebase_uid, dirty FROM {table} WHERE id = ?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };
        // What this account shared is its own again and waits to be
        // uploaded to the vault.
        for (table, id) in [
            ("collections", "f_mine"),
            ("collections", "f_mine_sub"),
            ("notes", "n_mine"),
            ("assets", "a_mine"),
        ] {
            assert_eq!(row(table, id), (None, None, 1), "{table} {id}");
        }
        let (share_id, role, owner, by_me): (Option<String>, Option<String>, Option<String>, i64) =
            conn.query_row(
                "SELECT share_id, shared_role, shared_owner, shared_by_me
                   FROM collections WHERE id = 'f_mine'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!((share_id, role, owner, by_me), (None, None, None, 0));

        // The vault's own rows are not touched a second time.
        assert_eq!(
            row("collections", "f_own"),
            (None, Some("item_f_own".into()), 0)
        );
        assert_eq!(row("notes", "n_own"), (None, Some("item_n_own".into()), 0));

        // What someone else shared stays as it is until a sync has asked
        // the server about it.
        assert_eq!(
            row("collections", "f_theirs"),
            (Some("scope_theirs".into()), Some("item_f_theirs".into()), 0)
        );
        assert_eq!(
            row("notes", "n_theirs"),
            (Some("scope_theirs".into()), Some("item_n_theirs".into()), 0)
        );

        // No cursor and no queued deletion of an old share is left.
        let kinds: Vec<String> = conn
            .prepare("SELECT kind FROM sync_state ORDER BY kind")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(kinds, vec!["vault".to_string()]);
        let waiting: Vec<String> = conn
            .prepare("SELECT etebase_uid FROM tombstones")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(waiting, vec!["item_gone".to_string()]);
    }

    #[test]
    fn v29_marks_no_existing_row_as_let_go() {
        let mut conn = v27_with_old_shares();

        run(&mut conn).unwrap();

        for table in ["collections", "notes", "assets"] {
            let released: i64 = conn
                .query_row(
                    &format!("SELECT COALESCE(SUM(released), 0) FROM {table}"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(released, 0, "{table}");
        }
    }

    #[test]
    fn a_dangling_owner_is_nulled_rather_than_blocking_the_upgrade() {
        let mut conn = v24_vault();

        run(&mut conn).expect("a dangling owner must not stop the vault opening");

        let owner: Option<String> = conn
            .query_row(
                "SELECT owning_note_id FROM assets WHERE id = 'a_orphan'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(owner, None);
        let refs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM asset_refs WHERE asset_id = 'a_orphan'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(refs, 0, "no reference to a note that does not exist");
        // And the next sweep collects it, since nothing points at it.
        assert_eq!(
            crate::assets::sweep_unreferenced_markdown_assets_inner(&conn).unwrap(),
            1
        );
    }
}

/// The schema version of a fully migrated database.
pub fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |migration| migration.to)
}

/// Exercise historical schemas using the same migration list as a real vault.
#[cfg(any(test, feature = "storage-proof"))]
pub(crate) fn verify_upgrades() -> AppResult<usize> {
    // Version 1 and every version from 24 on, each upgraded to the latest.
    // Built from MIGRATIONS, so a new migration is covered without an edit
    // here; a hand-kept list once stopped at 33 and skipped 34 onwards.
    let latest = latest_version();
    let versions: Vec<u32> = std::iter::once(1)
        .chain(
            MIGRATIONS
                .iter()
                .map(|migration| migration.to)
                .filter(|version| (24..latest).contains(version)),
        )
        .collect();
    for &version in &versions {
        let mut conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "OFF")?;
        for migration in MIGRATIONS
            .iter()
            .filter(|migration| migration.to <= version)
        {
            let tx = conn.transaction()?;
            tx.execute_batch(migration.sql)?;
            tx.pragma_update(None, "user_version", migration.to)?;
            tx.commit()?;
        }
        conn.execute("INSERT INTO notes(id, title, body, created, modified) VALUES ('upgrade_proof', 'Existing note', 'preserved upgrade content', 'old', 'old')", [])?;
        if version >= 24 {
            conn.execute("INSERT INTO assets(id, owning_note_id, mime_type, bytes, size, created, modified) VALUES ('upgrade_asset', 'upgrade_proof', 'image/png', X'01020304', 4, 'old', 'old')", [])?;
        }
        run(&mut conn)?;
        let reached: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if reached != latest {
            return Err(AppError::InvalidArg(format!(
                "Schema {version} upgrade stopped at {reached}, not {latest}"
            )));
        }
        let note = crate::notes::load(&conn, "upgrade_proof")?;
        if note.body != "preserved upgrade content"
            || crate::search::search(&conn, "upgrade")?.len() != 1
        {
            return Err(AppError::InvalidArg(format!(
                "Schema {version} upgrade lost note content or its search index"
            )));
        }
        if version >= 24 {
            let hash: String = conn.query_row(
                "SELECT content_hash FROM assets WHERE id = 'upgrade_asset'",
                [],
                |r| r.get(0),
            )?;
            if hash != crate::asset_hash::content_hash(&[1, 2, 3, 4]) {
                return Err(AppError::InvalidArg(format!(
                    "Schema {version} upgrade lost its asset hash"
                )));
            }
        }
        run(&mut conn)?;
    }
    Ok(versions.len())
}
