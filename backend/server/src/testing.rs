//! Database access for unit tests that need the real thing.
//!
//! Uses the same database as the integration tests: the one `compose.dev.yml`
//! starts, or whatever `MINDSTREAM_TEST_DATABASE_URL` names.

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

pub fn database_url() -> String {
    std::env::var("MINDSTREAM_TEST_DATABASE_URL").unwrap_or_else(|_| {
        "postgres://mindstream:mindstream@127.0.0.1:15432/mindstream".to_owned()
    })
}

pub async fn pool() -> PgPool {
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url())
        .await
        .unwrap_or_else(|err| {
            panic!(
                "these tests need Postgres ({err}). Run `docker compose -f                  backend/server/compose.dev.yml up -d`, or set MINDSTREAM_TEST_DATABASE_URL."
            )
        });
    let blobs = crate::blob::BlobStore::open(
        std::env::temp_dir().join(format!("mindstream-unit-test-blobs-{}", std::process::id())),
    )
    .await
    .expect("a blob directory");
    crate::generation::prepare(&pool, &blobs, "under test", crate::Role::Serve)
        .await
        .expect("a database at this data generation");
    pool
}
