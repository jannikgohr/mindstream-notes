-- A deleted vault no longer counts as the account's vault, so the one-vault
-- index lets the account make another. Deleting one clears the flag from
-- now on; this clears it on vaults deleted before.
UPDATE collections c SET vault = FALSE
WHERE c.vault AND EXISTS (
    SELECT 1 FROM items i JOIN revisions r ON r.item_id = i.id AND r.uid = i.revision_uid
    WHERE i.collection_id = c.id AND i.is_main AND r.deleted
);
