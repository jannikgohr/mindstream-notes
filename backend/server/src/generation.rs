//! Which server releases can use the data in a database.
//!
//! A release whose data an older server cannot read, or that cannot read an
//! older server's data, bumps [`DATA_GENERATION`]. The check runs before any
//! migration, because once this server's migrations are applied the previous
//! server refuses the database and the admin has no way back.

use sqlx::PgPool;

use crate::blob::BlobStore;
use crate::{blob_dir, Role, StartError};

/// 1 is everything before 0.5.0, which never recorded a generation.
pub const DATA_GENERATION: i32 = 2;

/// The release that introduced [`DATA_GENERATION`]. Bump the two together:
/// the refusal links to the docs as they were in this release's tag.
pub const DATA_GENERATION_RELEASE: &str = "v0.5.0";

/// A section of the server administration docs as they were in this
/// release's tag.
pub(crate) fn docs_link(section: &str) -> String {
    format!(
        "https://github.com/jannikgohr/mindstream-notes/blob/{DATA_GENERATION_RELEASE}/docs/server-administration.md#{section}"
    )
}

/// Bring an empty database up to this release, or the schema of one at this
/// release's generation up to date, and check that `blobs` belongs to it.
/// Refuses anything else and changes nothing in the database. Only
/// [`Role::Serve`] pairs a blob directory that is not paired yet.
///
/// Everything runs in one transaction, so a first start that fails partway
/// leaves the database as empty as it found it. `database` names it in a
/// refusal.
pub(crate) async fn prepare(
    pool: &PgPool,
    blobs: &BlobStore,
    database: &str,
    role: Role,
) -> Result<(), StartError> {
    let mut tx = pool.begin().await.map_err(StartError::Database)?;
    // Two servers starting on one empty database would both see it empty.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('mindstream data generation'))")
        .execute(&mut *tx)
        .await
        .map_err(StartError::Database)?;
    let (recorded, ours): (bool, bool) = sqlx::query_as(
        "SELECT to_regclass('data_generation') IS NOT NULL,
                to_regclass('_sqlx_migrations') IS NOT NULL
                OR to_regclass('accounts') IS NOT NULL",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(StartError::Database)?;
    let generation: Option<i32> = if recorded {
        sqlx::query_scalar("SELECT max(generation) FROM data_generation")
            .fetch_one(&mut *tx)
            .await
            .map_err(StartError::Database)?
    } else {
        None
    };
    match generation {
        Some(found) if found > DATA_GENERATION => return Err(StartError::NewerData(found)),
        Some(DATA_GENERATION) => {}
        _ if recorded || ours => return Err(StartError::OldData),
        _ => {}
    }
    sqlx::migrate!("./migrations")
        .run(&mut *tx)
        .await
        .map_err(StartError::Migration)?;
    if !recorded {
        sqlx::query("CREATE TABLE data_generation (generation integer NOT NULL)")
            .execute(&mut *tx)
            .await
            .map_err(StartError::Database)?;
        sqlx::query("INSERT INTO data_generation (generation) VALUES ($1)")
            .bind(DATA_GENERATION)
            .execute(&mut *tx)
            .await
            .map_err(StartError::Database)?;
    }
    blob_dir::check(&mut tx, blobs, database, role).await?;
    tx.commit().await.map_err(StartError::Database)
}
