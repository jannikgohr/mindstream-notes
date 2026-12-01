-- The format of each space: what shape the items in it take. It only rises,
-- and only the owner raises it. An item write declares the format its client
-- reads and writes, and one that is not the space's is refused, so an app
-- too old for a space cannot write into it whatever it checks itself.
ALTER TABLE collections ADD COLUMN format INTEGER NOT NULL DEFAULT 1 CHECK (format >= 1);
ALTER TABLE collections ALTER COLUMN format DROP DEFAULT;
