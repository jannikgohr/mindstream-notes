//! What a new release does to a database that is already in use.
//!
//! Every other test starts from an empty schema, which records the current
//! data generation on its first start.

mod common;

use std::path::{Path, PathBuf};

use mindstream_server::{AppState, Config, Role, StartError, DATA_GENERATION};
use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;

/// A schema of its own in the test database, so that its migrations start
/// from nothing, and a pool that reaches it.
async fn empty_schema() -> (String, PgPool) {
    let schema = format!("upgrade_{}", common::unique());
    let main = PgPool::connect_lazy(&common::database_url()).unwrap();
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&main)
        .await
        .unwrap();
    main.close().await;
    let options: PgConnectOptions = common::database_url().parse().unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options.options([("search_path", schema.as_str())]))
        .await
        .unwrap();
    (schema, pool)
}

async fn drop_schema(schema: &str, pool: PgPool) {
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

async fn start(schema: &str) -> Result<AppState, StartError> {
    start_with(schema, &blob_dir(schema)).await
}

fn blob_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mindstream-upgrade-blobs-{name}"))
}

/// A server's start, without what a serving server runs in the background,
/// so that nothing of it is left to touch the schema or blob directory.
async fn start_with(schema: &str, blob_dir: &Path) -> Result<AppState, StartError> {
    let config = Config::for_tests(
        common::database_url_with(&format!("options=-c%20search_path%3D{schema}")),
        blob_dir.to_owned(),
    );
    AppState::open(config, Role::Serve).await
}

/// Put a blob into `dir` where the server would have, written long enough
/// ago that the sweep for unused blobs takes it for its own.
fn old_blob(dir: &Path) -> PathBuf {
    let blob = dir.join("Ab/AbCdEf/AAAAAAAAAAAAAAAAAAAAAA");
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, b"attachment bytes").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&blob)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    blob
}

async fn table_count(schema: &str, pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM pg_tables WHERE schemaname = $1")
        .bind(schema)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn recorded_generation(pool: &PgPool) -> i32 {
    sqlx::query_scalar("SELECT generation FROM data_generation")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Every column of every table in the schema, and the migrations it has.
async fn shape(schema: &str, pool: &PgPool) -> (Vec<(String, String)>, Vec<i64>) {
    let columns = sqlx::query_as(
        "SELECT table_name::text, column_name::text FROM information_schema.columns
         WHERE table_schema = $1 ORDER BY 1, 2",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .unwrap();
    let migrations = sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
        .fetch_all(pool)
        .await
        .unwrap();
    (columns, migrations)
}

/// The migrations up to and including `last`, as they are in the source tree.
async fn migrations_up_to(last: u32) -> (Migrator, PathBuf) {
    let all = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let some = std::env::temp_dir().join(format!("mindstream-upgrade-{}", common::unique()));
    std::fs::create_dir(&some).unwrap();
    for entry in std::fs::read_dir(all).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if name[..4].parse::<u32>().unwrap() <= last {
            std::fs::copy(&path, some.join(name)).unwrap();
        }
    }
    (Migrator::new(some.as_path()).await.unwrap(), some)
}

/// Two collections, as the last release left them: a shared one that has
/// been written to, with an invitation and a link waiting and someone taken
/// out, and one that holds only itself.
const IN_USE: &str = r"
INSERT INTO accounts (username, username_key, email, version, salt, login_pubkey, pubkey,
                      encrypted_content)
SELECT name, name, name || '@test.local', 1, '\x00'::bytea, '\x00'::bytea, '\x00'::bytea,
       '\x00'::bytea
FROM unnest(ARRAY['owner', 'guest', 'gone', 'waiting']) AS name;

INSERT INTO collections (uid, owner_id, stoken, bytes_used)
SELECT uid, (SELECT id FROM accounts WHERE username = 'owner'), 9, 1
FROM unnest(ARRAY['shared', 'plain']) AS uid;

INSERT INTO items (collection_id, uid, version, encryption_key, is_main, revision_uid, stoken)
SELECT c.id, i.uid, 1, i.key, i.main, i.revision, 9
FROM collections c
JOIN (VALUES ('shared', 'main', NULL::bytea, TRUE, 'rev-1'),
             ('shared', 'note', '\x010203'::bytea, FALSE, 'rev-3'),
             ('plain', 'main', NULL::bytea, TRUE, 'rev-4'))
     AS i(collection, uid, key, main, revision) ON i.collection = c.uid;

INSERT INTO chunks (collection_id, uid, size, data)
SELECT c.id, k.uid, k.size, decode(repeat('00', k.size), 'hex')
FROM collections c
JOIN (VALUES ('chunk-a', 100), ('chunk-b', 50)) AS k(uid, size) ON c.uid = 'shared';

INSERT INTO revisions (item_id, uid, meta, deleted, chunk_ids, stoken)
SELECT i.id, r.uid, decode(repeat('00', r.meta), 'hex'), FALSE,
       ARRAY(SELECT k.id FROM chunks k
             WHERE k.collection_id = i.collection_id AND k.uid = ANY(r.chunks)
             ORDER BY k.uid), 9
FROM items i
JOIN collections c ON c.id = i.collection_id
JOIN (VALUES ('shared', 'main', 'rev-1', 10, ARRAY[]::text[]),
             ('shared', 'note', 'rev-2', 5, ARRAY['chunk-a']),
             ('shared', 'note', 'rev-3', 20, ARRAY['chunk-a', 'chunk-b']),
             ('plain', 'main', 'rev-4', 10, ARRAY[]::text[]))
     AS r(collection, item, uid, meta, chunks)
     ON r.collection = c.uid AND r.item = i.uid;

INSERT INTO members (collection_id, account_id, access_level, encryption_key, collection_type,
                     stoken)
SELECT c.id, a.id, 1, '\x01020304'::bytea, '\x010203040506'::bytea, 9
FROM collections c
JOIN accounts a ON a.username = 'owner' OR (a.username = 'guest' AND c.uid = 'shared');

INSERT INTO invitations (uid, version, collection_id, from_account_id, to_account_id,
                         access_level, signed_encryption_key)
SELECT 'inv', 1, c.id, c.owner_id, a.id, 2, '\x01020304050607'::bytea
FROM collections c JOIN accounts a ON a.username = 'waiting' WHERE c.uid = 'shared';

INSERT INTO invite_links (uid, version, collection_id, from_account_id, access_level,
                          signed_encryption_key, claim_pubkey, max_uses, expires_at)
SELECT 'link', 1, c.id, c.owner_id, 2, '\x0102030405'::bytea, '\x010203040506'::bytea, 5,
       now() + interval '1 day'
FROM collections c WHERE c.uid = 'shared';

INSERT INTO removed_members (collection_id, account_id, stoken)
SELECT c.id, a.id, 9
FROM collections c JOIN accounts a ON a.username = 'gone' WHERE c.uid = 'shared';
";

#[tokio::test]
async fn an_empty_database_records_its_generation_and_starts_again() {
    let (schema, pool) = empty_schema().await;

    start(&schema).await.expect("a fresh start");
    assert_eq!(recorded_generation(&pool).await, DATA_GENERATION);
    let fresh = shape(&schema, &pool).await;

    start(&schema).await.expect("a second start");
    assert_eq!(recorded_generation(&pool).await, DATA_GENERATION);
    assert_eq!(shape(&schema, &pool).await, fresh);

    drop_schema(&schema, pool).await;
}

#[tokio::test]
async fn data_from_the_last_release_is_refused_and_left_alone() {
    let (schema, pool) = empty_schema().await;
    let (last_release, copied) = migrations_up_to(11).await;
    last_release.run(&pool).await.unwrap();
    sqlx::raw_sql(IN_USE).execute(&pool).await.unwrap();
    let before = shape(&schema, &pool).await;

    let refused = start(&schema).await.err().expect("old data is refused");
    assert!(matches!(refused, StartError::OldData), "{refused}");
    assert_eq!(shape(&schema, &pool).await, before);
    let accounts: i64 = sqlx::query_scalar("SELECT count(*) FROM accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(accounts, 4);

    drop_schema(&schema, pool).await;
    std::fs::remove_dir_all(copied).unwrap();
}

#[tokio::test]
async fn data_from_a_newer_server_is_refused() {
    let (schema, pool) = empty_schema().await;
    start(&schema).await.expect("a fresh start");
    sqlx::query("UPDATE data_generation SET generation = generation + 1")
        .execute(&pool)
        .await
        .unwrap();
    let before = shape(&schema, &pool).await;

    let refused = start(&schema).await.err().expect("newer data is refused");
    assert!(
        matches!(refused, StartError::NewerData(found) if found == DATA_GENERATION + 1),
        "{refused}"
    );
    assert_eq!(shape(&schema, &pool).await, before);

    drop_schema(&schema, pool).await;
}

/// A first start that fails after the migrations ran, here because a domain
/// holds the type name the generation's table needs, leaves nothing behind
/// that would look like old data.
#[tokio::test]
async fn a_first_start_that_fails_late_leaves_the_database_empty() {
    let (schema, pool) = empty_schema().await;
    sqlx::query("CREATE DOMAIN data_generation AS integer")
        .execute(&pool)
        .await
        .unwrap();

    let failed = start(&schema)
        .await
        .err()
        .expect("the generation cannot be recorded");
    assert!(
        failed
            .to_string()
            .contains("type \"data_generation\" already exists"),
        "{failed}"
    );
    let tables: i64 = sqlx::query_scalar("SELECT count(*) FROM pg_tables WHERE schemaname = $1")
        .bind(&schema)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(tables, 0);

    sqlx::query("DROP DOMAIN data_generation")
        .execute(&pool)
        .await
        .unwrap();
    start(&schema).await.expect("the next start begins afresh");
    assert_eq!(recorded_generation(&pool).await, DATA_GENERATION);

    drop_schema(&schema, pool).await;
}

/// The blob directory of a server whose database is gone, here an old
/// release's: a fresh database must not take its blobs for unused ones.
#[tokio::test]
async fn a_fresh_database_refuses_a_blob_directory_that_holds_blobs() {
    let (schema, pool) = empty_schema().await;
    let dir = blob_dir(&schema);
    let blob = old_blob(&dir);
    let old_key = "A".repeat(43);
    std::fs::write(dir.join("secret.key"), &old_key).unwrap();

    for _ in 0..2 {
        let refused = start_with(&schema, &dir)
            .await
            .err()
            .expect("the blobs of other data are refused");
        let message = refused.to_string();
        assert!(message.contains(&dir.display().to_string()), "{message}");
        assert!(message.contains("empty blob directory"), "{message}");
        assert!(blob.exists());
        assert_eq!(table_count(&schema, &pool).await, 0);
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("secret.key")).unwrap(),
        old_key
    );

    drop_schema(&schema, pool).await;
    std::fs::remove_dir_all(dir).unwrap();
}

/// A blob directory belongs to the database it was first used with, and is
/// refused with any other, either way round.
#[tokio::test]
async fn a_blob_directory_and_a_database_of_different_pairs_are_refused() {
    let (first, first_pool) = empty_schema().await;
    let (second, second_pool) = empty_schema().await;
    let (first_dir, second_dir) = (blob_dir(&first), blob_dir(&second));
    start_with(&first, &first_dir).await.expect("first pair");
    start_with(&second, &second_dir).await.expect("second pair");
    let blob = old_blob(&first_dir);

    for (schema, dir) in [(&second, &first_dir), (&first, &second_dir)] {
        let refused = start_with(schema, dir)
            .await
            .err()
            .expect("a directory of another database is refused");
        let message = refused.to_string();
        assert!(message.contains(&dir.display().to_string()), "{message}");
    }
    assert!(blob.exists());
    start_with(&first, &first_dir)
        .await
        .expect("first pair again");

    drop_schema(&first, first_pool).await;
    drop_schema(&second, second_pool).await;
    std::fs::remove_dir_all(first_dir).unwrap();
    std::fs::remove_dir_all(second_dir).unwrap();
}

/// A directory that lost its marker is refused while it holds blobs, and
/// the refusal says how to give it back.
#[tokio::test]
async fn a_directory_with_blobs_but_no_marker_is_refused_until_it_gets_one() {
    let (schema, pool) = empty_schema().await;
    let dir = blob_dir(&schema);
    start_with(&schema, &dir).await.expect("a fresh start");
    let id: String = sqlx::query_scalar("SELECT id FROM blob_directory")
        .fetch_one(&pool)
        .await
        .unwrap();
    std::fs::remove_file(dir.join("database.id")).unwrap();
    let blob = old_blob(&dir);

    let refused = start_with(&schema, &dir)
        .await
        .err()
        .expect("blobs without a marker are refused");
    assert!(refused.to_string().contains(&id), "{refused}");
    assert!(blob.exists());

    std::fs::write(dir.join("database.id"), &id).unwrap();
    start_with(&schema, &dir).await.expect("the marker is back");

    drop_schema(&schema, pool).await;
    std::fs::remove_dir_all(dir).unwrap();
}

/// A database that holds accounts but no id is from before the check, and
/// is paired with the blob directory it has been using.
#[tokio::test]
async fn a_database_from_before_the_check_keeps_its_blob_directory() {
    let (schema, pool) = empty_schema().await;
    let dir = blob_dir(&schema);
    start_with(&schema, &dir).await.expect("a fresh start");
    sqlx::query("DELETE FROM blob_directory")
        .execute(&pool)
        .await
        .unwrap();
    std::fs::remove_file(dir.join("database.id")).unwrap();
    sqlx::query(
        r"INSERT INTO accounts (username, username_key, email, version, salt, login_pubkey,
                                pubkey, encrypted_content)
          VALUES ('owner', 'owner', 'owner@test.local', 1, '\x00', '\x00', '\x00', '\x00')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let blob = old_blob(&dir);

    start_with(&schema, &dir).await.expect("paired as it was");
    let id: String = sqlx::query_scalar("SELECT id FROM blob_directory")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("database.id"))
            .unwrap()
            .trim(),
        id
    );
    assert!(blob.exists());

    drop_schema(&schema, pool).await;
    std::fs::remove_dir_all(dir).unwrap();
}

/// A new database does not take over the directory of another one, even an
/// empty one: the other would sweep what the new one writes there.
#[tokio::test]
async fn a_fresh_database_refuses_the_empty_directory_of_another() {
    let (first, first_pool) = empty_schema().await;
    let (second, second_pool) = empty_schema().await;
    let dir = blob_dir(&first);
    start_with(&first, &dir).await.expect("first pair");

    let refused = start_with(&second, &dir)
        .await
        .err()
        .expect("the directory of another database is refused");
    assert!(refused.to_string().contains("database.id"), "{refused}");
    assert_eq!(table_count(&second, &second_pool).await, 0);

    drop_schema(&first, first_pool).await;
    drop_schema(&second, second_pool).await;
    std::fs::remove_dir_all(dir).unwrap();
}

/// A vault deleted before deleting one cleared its flag stops counting as
/// the account's vault, so the account can make another.
#[tokio::test]
async fn a_vault_deleted_before_stops_counting_as_the_vault() {
    let (schema, pool) = empty_schema().await;
    let (before, copied) = migrations_up_to(14).await;
    before.run(&pool).await.unwrap();
    sqlx::query("CREATE TABLE data_generation (generation integer NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO data_generation (generation) VALUES ($1)")
        .bind(DATA_GENERATION)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        r"
INSERT INTO accounts (username, username_key, email, version, salt, login_pubkey, pubkey,
                      encrypted_content)
SELECT name, name, name || '@test.local', 1, '\x00'::bytea, '\x00'::bytea, '\x00'::bytea,
       '\x00'::bytea
FROM unnest(ARRAY['deleted', 'kept']) AS name;

INSERT INTO collections (uid, owner_id, stoken, bytes_used, format, vault)
SELECT username, id, 9, 1, 1, TRUE FROM accounts;

INSERT INTO items (collection_id, uid, version, encryption_key, is_main, revision_uid, stoken)
SELECT id, uid, 1, NULL, TRUE, 'rev-' || uid, 9 FROM collections;

INSERT INTO revisions (item_id, uid, meta, deleted, chunk_ids, stoken)
SELECT i.id, i.revision_uid, '\x00'::bytea, c.uid = 'deleted', ARRAY[]::bigint[], 9
FROM items i JOIN collections c ON c.id = i.collection_id;
",
    )
    .execute(&pool)
    .await
    .unwrap();

    start(&schema)
        .await
        .expect("a start that applies the migration");
    let vaults: Vec<(String, bool)> =
        sqlx::query_as("SELECT uid, vault FROM collections ORDER BY uid")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        vaults,
        [("deleted".to_owned(), false), ("kept".to_owned(), true)]
    );

    drop_schema(&schema, pool).await;
    std::fs::remove_dir_all(copied).unwrap();
    std::fs::remove_dir_all(blob_dir(&schema)).unwrap();
}
