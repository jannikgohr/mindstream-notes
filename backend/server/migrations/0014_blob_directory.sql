-- The id written into the blob directory this database uses. A server
-- started on a database and a blob directory that do not belong together
-- would delete the directory's blobs as unused, so it refuses to start.
CREATE TABLE blob_directory (
    one BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (one),
    id  TEXT NOT NULL
);
