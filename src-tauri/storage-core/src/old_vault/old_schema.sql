-- The schema of Mindstream before the 0.5 baseline, for tests: the SQL of
-- each entry in src-tauri/storage-core/src/migrations.rs at commit 7048fa00,
-- copied unchanged, one block per user_version. Version 35 is v0.4.0.
-- migration 1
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
-- migration 2
INSERT OR IGNORE INTO collections(
                id, parent_collection_id, name, position, created, modified
            ) VALUES (
                'trash', NULL, 'Trash', 9999999,
                '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z'
            );
-- migration 3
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
-- migration 4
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
-- migration 5
ALTER TABLE notes ADD COLUMN crypto_key     BLOB;
            ALTER TABLE notes ADD COLUMN payload_schema INTEGER NOT NULL DEFAULT 1;
-- migration 6
ALTER TABLE notes ADD COLUMN favourite INTEGER NOT NULL DEFAULT 0;
            CREATE INDEX idx_notes_favourite ON notes(favourite) WHERE favourite = 1;
-- migration 7
ALTER TABLE notes DROP COLUMN crypto_key;
-- migration 8
ALTER TABLE notes ADD COLUMN note_kind TEXT NOT NULL DEFAULT 'markdown';
-- migration 9
UPDATE notes
            SET yrs_state = NULL, payload_schema = 1, dirty = 1
            WHERE note_kind = 'freeform';
-- migration 10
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
-- migration 11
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
-- migration 12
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
-- migration 13
ALTER TABLE notes ADD COLUMN pdf_text TEXT;
-- migration 14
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
-- migration 15
ALTER TABLE note_versions ADD COLUMN tokens_added   INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE note_versions ADD COLUMN tokens_removed INTEGER NOT NULL DEFAULT 0;
-- migration 16
ALTER TABLE notes ADD COLUMN tags_state BLOB;
-- migration 17
ALTER TABLE collections ADD COLUMN share_id TEXT;
            ALTER TABLE collections ADD COLUMN shared_role TEXT;
            ALTER TABLE collections ADD COLUMN shared_owner TEXT;
            ALTER TABLE collections ADD COLUMN shared_by_me INTEGER NOT NULL DEFAULT 0;

            CREATE INDEX idx_collections_share_id ON collections(share_id) WHERE share_id IS NOT NULL;
            CREATE INDEX idx_collections_shared_role ON collections(shared_role) WHERE shared_role IS NOT NULL;
            CREATE INDEX idx_collections_shared_by_me ON collections(shared_by_me) WHERE shared_by_me = 1;
-- migration 18
ALTER TABLE collections ADD COLUMN share_scope_id TEXT;
            ALTER TABLE notes       ADD COLUMN share_scope_id TEXT;
            ALTER TABLE assets      ADD COLUMN share_scope_id TEXT;

            CREATE INDEX idx_collections_share_scope ON collections(share_scope_id) WHERE share_scope_id IS NOT NULL;
            CREATE INDEX idx_notes_share_scope       ON notes(share_scope_id)       WHERE share_scope_id IS NOT NULL;
            CREATE INDEX idx_assets_share_scope      ON assets(share_scope_id)      WHERE share_scope_id IS NOT NULL;
-- migration 19
ALTER TABLE tombstones ADD COLUMN share_scope_id TEXT;
-- migration 20
ALTER TABLE sync_state ADD COLUMN reconcile_passes_left INTEGER NOT NULL DEFAULT 3;
-- migration 21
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
-- migration 22
ALTER TABLE plugins ADD COLUMN signer TEXT;
            ALTER TABLE plugins ADD COLUMN signature_status TEXT NOT NULL DEFAULT 'unsigned';
-- migration 23
CREATE TABLE custom_dictionary (
                word        TEXT NOT NULL,
                word_folded TEXT NOT NULL PRIMARY KEY,
                created     TEXT NOT NULL
            );
-- migration 24
CREATE TABLE plugin_settings (
                plugin_id  TEXT NOT NULL,
                key        TEXT NOT NULL,
                value      TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY (plugin_id, key)
            );
-- migration 25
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
-- migration 26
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
-- migration 27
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
-- migration 28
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
-- migration 29
ALTER TABLE collections ADD COLUMN released INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE notes ADD COLUMN released INTEGER NOT NULL DEFAULT 0;
            ALTER TABLE assets ADD COLUMN released INTEGER NOT NULL DEFAULT 0;
-- migration 30
CREATE TABLE IF NOT EXISTS known_keys (
                server     TEXT NOT NULL,
                username   TEXT NOT NULL,
                pubkey     BLOB NOT NULL,
                first_seen TEXT NOT NULL,
                PRIMARY KEY (server, username)
            ) WITHOUT ROWID;
-- migration 31
CREATE TABLE IF NOT EXISTS room_keys (
                note_id TEXT PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
                sealed  BLOB NOT NULL
            ) WITHOUT ROWID;
-- migration 32
CREATE TABLE IF NOT EXISTS local_migrations (
                id TEXT PRIMARY KEY,
                completed TEXT NOT NULL,
                source_hash TEXT NOT NULL
            );
-- migration 33
CREATE TABLE IF NOT EXISTS plugin_installations (
                plugin_id TEXT PRIMARY KEY,
                generation TEXT NOT NULL
            );
-- migration 34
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
-- migration 35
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
-- migration 36
CREATE INDEX idx_notes_summary ON notes(
                parent_collection_id, position, title, id, created, modified,
                trashed_at, favourite, etebase_uid, note_kind
            );
            DROP INDEX idx_notes_parent;
-- migration 37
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
-- migration 38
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
-- migration 39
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
-- migration 40
ALTER TABLE tombstones ADD COLUMN seen_etag TEXT;
            ALTER TABLE tombstones ADD COLUMN row_id TEXT;
-- migration 41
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
