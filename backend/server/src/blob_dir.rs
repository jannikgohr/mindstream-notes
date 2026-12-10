//! Which database a blob directory belongs to.
//!
//! The server deletes blobs that no chunk row points into. Started on a
//! database other than the one that wrote them, a new one above all, it
//! would take every blob for unused. So the directory and the database both
//! hold an id, and a start where they do not match is refused before
//! anything is deleted.

use std::io::{self, Write};
use std::path::Path;

use sqlx::PgConnection;

use crate::blob::BlobStore;
use crate::keys::{random_bytes, to_base64};
use crate::{generation, Role, StartError, RUN_WHERE_SERVED};

/// The file in the blob directory that holds the id.
pub const MARKER: &str = "database.id";

/// Check that `blobs` belongs to the database, and for [`Role::Serve`] pair
/// the two when the directory holds no blobs yet. Runs inside the transaction that prepares
/// the database, so a refusal leaves it as it was.
pub(crate) async fn check(
    conn: &mut PgConnection,
    blobs: &BlobStore,
    database: &str,
    role: Role,
) -> Result<(), StartError> {
    let recorded: Option<String> = sqlx::query_scalar("SELECT id FROM blob_directory")
        .fetch_optional(&mut *conn)
        .await
        .map_err(StartError::Database)?;
    let marker_path = blobs.root().join(MARKER);
    let marker = read_marker(&marker_path).await.map_err(StartError::Blobs)?;
    let holds_blobs = blobs.holds_any().await.map_err(StartError::Blobs)?;
    let refuse = |reason: String, hint: Option<String>| {
        Err(StartError::OtherBlobs(refusal(
            blobs.root(),
            database,
            &reason,
            hint,
        )))
    };
    match (recorded, marker) {
        (Some(recorded), Some(marker)) if recorded == marker => Ok(()),
        (Some(recorded), Some(marker)) => refuse(
            format!("the directory was set up for database {marker}, and this is {recorded}"),
            None,
        ),
        // Even empty, the directory may still be its database's. Taking
        // its id would let that database sweep what this one writes.
        (None, Some(marker)) => refuse(
            format!("the directory was set up for database {marker}, and this database has no id"),
            Some(format!(
                "Remove {} only if no server uses the directory any more, for example when \
                 a first start stopped before it finished.",
                marker_path.display()
            )),
        ),
        (_, None) if role == Role::Admin => Err(StartError::NotServed(format!(
            "The blob directory {} has no {MARKER} file, so no server on the database \
             {database} has used it. Nothing was changed.\n{RUN_WHERE_SERVED}",
            blobs.root().display()
        ))),
        (Some(recorded), None) if holds_blobs => refuse(
            format!("the directory holds blobs but no {MARKER} file"),
            Some(format!(
                "If the directory does belong to this database, write {recorded} into {}.",
                marker_path.display()
            )),
        ),
        (recorded, None) => {
            if recorded.is_none() && holds_blobs && is_empty(conn).await? {
                return refuse(
                    "the database is new, and the directory holds blobs it did not write".into(),
                    None,
                );
            }
            // A database from before this check, with blobs of its own, is
            // paired with the directory it has been using.
            let id = recorded
                .clone()
                .unwrap_or_else(|| to_base64(&random_bytes::<16>()));
            let path = marker_path.clone();
            let written = id.clone();
            tokio::task::spawn_blocking(move || write_marker(&path, &written))
                .await
                .map_err(|err| StartError::Blobs(io::Error::other(err)))?
                .map_err(StartError::Blobs)?;
            if recorded.is_none() {
                sqlx::query("INSERT INTO blob_directory (id) VALUES ($1)")
                    .bind(id)
                    .execute(&mut *conn)
                    .await
                    .map_err(StartError::Database)?;
            }
            Ok(())
        }
    }
}

async fn is_empty(conn: &mut PgConnection) -> Result<bool, StartError> {
    sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM accounts)")
        .fetch_one(conn)
        .await
        .map_err(StartError::Database)
}

fn refusal(dir: &Path, database: &str, reason: &str, hint: Option<String>) -> String {
    let hint = hint.map(|hint| format!("{hint}\n")).unwrap_or_default();
    format!(
        "The blob directory {} belongs to other data than the database {database}: {reason}. \
         Nothing was changed. On a database that did not write them, the server would \
         delete the directory's blobs as unused.\n\
         To start without that data, point MINDSTREAM_BLOB_DIR at an empty blob directory.\n\
         To keep it, point the server at the database the directory was used with, restored \
         from a backup if need be.\n\
         {hint}\
         See {}",
        dir.display(),
        generation::docs_link("blob-directory")
    )
}

async fn read_marker(path: &Path) -> io::Result<Option<String>> {
    match tokio::fs::read_to_string(path).await {
        Ok(text) => Ok(Some(text.trim().to_owned())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// On disk, name and all, before the database commits the id: a marker
/// lost to a power cut would make the next start refuse the directory.
fn write_marker(path: &Path, id: &str) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(format!("{id}\n").as_bytes())?;
    file.sync_all()?;
    #[cfg(unix)]
    std::fs::File::open(path.parent().expect("the marker is in a directory"))?.sync_all()?;
    Ok(())
}
