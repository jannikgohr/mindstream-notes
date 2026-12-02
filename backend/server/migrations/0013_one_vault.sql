-- An account has one vault. A client says it is making the vault, and the
-- index refuses a second one, also when two devices make theirs at once.
ALTER TABLE collections ADD COLUMN vault BOOLEAN NOT NULL DEFAULT FALSE;
CREATE UNIQUE INDEX collections_one_vault ON collections (owner_id) WHERE vault;
