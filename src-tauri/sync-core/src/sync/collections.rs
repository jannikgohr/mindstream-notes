//! Finding the Etebase Collection that is the vault, or making it.
//!
//! The server keeps one vault per account and refuses a second, also when
//! two new devices make theirs at the same moment. The device it refuses
//! uses the vault that is there.

use super::*;
use crate::error::from_server;

/// What [`ensure_vault`] asks of the server: the collection manager, or a
/// stand-in in tests.
#[maybe_async::maybe_async(AFIT)]
#[allow(async_fn_in_trait)]
pub trait VaultServer {
    type Collection: Clone;
    fn uid(collection: &Self::Collection) -> &str;
    fn usable(collection: &Self::Collection) -> bool;
    async fn fetch(&self, uid: &str) -> AppResult<Self::Collection>;
    async fn list(&self) -> AppResult<Vec<Self::Collection>>;
    /// Make the vault, with `record` as its content. `None` when the server
    /// has one for the account already.
    async fn create(&self, record: &[u8]) -> AppResult<Option<Self::Collection>>;
}

#[maybe_async::maybe_async(AFIT)]
impl VaultServer for CollectionManager {
    type Collection = Collection;

    fn uid(collection: &Collection) -> &str {
        collection.uid()
    }

    fn usable(collection: &Collection) -> bool {
        usable_vault_collection(&VaultCollectionCandidate::from(collection))
    }

    #[maybe_async::maybe_async]
    async fn fetch(&self, uid: &str) -> AppResult<Collection> {
        CollectionManager::fetch(self, uid, None)
            .await
            .map_err(|e| from_server(format_args!("fetch {COLLECTION_TYPE_VAULT}"), e))
    }

    #[maybe_async::maybe_async]
    async fn list(&self) -> AppResult<Vec<Collection>> {
        Ok(CollectionManager::list(self, COLLECTION_TYPE_VAULT, None)
            .await
            .map_err(|e| from_server(format_args!("list {COLLECTION_TYPE_VAULT}"), e))?
            .data()
            .to_vec())
    }

    #[maybe_async::maybe_async]
    async fn create(&self, record: &[u8]) -> AppResult<Option<Collection>> {
        let mut meta = ItemMetadata::new();
        meta.set_name(Some("Mindstream Notes"))
            .set_mtime(Some(now_unix_ms()));
        let col = CollectionManager::create(self, COLLECTION_TYPE_VAULT, &meta, record)
            .map_err(|e| AppError::InvalidArg(format!("create {COLLECTION_TYPE_VAULT}: {e}")))?;
        match self.upload_vault(&col).await {
            Ok(()) => Ok(Some(col)),
            Err(EtebaseError::Conflict(detail)) => {
                log::info!("[sync] the server has a vault for this account already ({detail})");
                Ok(None)
            }
            Err(e) => Err(from_server(
                format_args!("upload {COLLECTION_TYPE_VAULT}"),
                e,
            )),
        }
    }
}

/// A vault the server has that this device can use.
#[maybe_async::maybe_async]
async fn usable_vault<S: VaultServer>(server: &S) -> AppResult<Option<S::Collection>> {
    Ok(server.list().await?.into_iter().find(|col| S::usable(col)))
}

/// The account's vault collection: the one this device uses, or else the
/// one the server has, or else a new one.
///
/// A cached vault that the opening list of the sync has, or that fetches, is
/// used as it is. `listed` is what that list returned for the vault's type.
#[maybe_async::maybe_async]
pub async fn ensure_vault<S: VaultServer>(
    db: &Db,
    server: &S,
    listed: &[S::Collection],
) -> AppResult<S::Collection> {
    let cached = db.with_conn(mindstream_storage_core::spaces::vault_collection)?;
    if let Some(uid) = &cached {
        let known = match listed.iter().find(|col| S::uid(col) == uid.as_str()) {
            Some(col) => Ok(col.clone()),
            None => server.fetch(uid).await,
        };
        match known {
            Ok(col) if S::usable(&col) => return Ok(col),
            Ok(_) => log::warn!("[sync] the vault collection {uid} cannot be used any more"),
            Err(e) => log::warn!("[sync] the vault collection {uid} cannot be fetched: {e}"),
        }
    }

    let vault = match usable_vault(server).await? {
        Some(vault) => vault,
        None => match server.create(&retention::new_record(db)?).await? {
            Some(vault) => vault,
            // Another device of the account made the vault since the list.
            None => usable_vault(server).await?.ok_or_else(|| {
                AppError::InvalidArg(
                    "the server refused a vault for this account and lists none".into(),
                )
            })?,
        },
    };
    if cached.as_deref() != Some(S::uid(&vault)) {
        switch_to_collection(db, S::uid(&vault))?;
    }
    Ok(vault)
}

/// Move this device onto the vault collection `uid`. Clears the pull
/// cursor, and routes every vault row back through push's create path by
/// forgetting its item and marking it for a push. The collection
/// holds the copies other devices made; rows meet them by id on the next
/// pull, and rows only this device had are created there. Shared folders'
/// rows keep their own routing.
pub(super) fn switch_to_collection(db: &Db, uid: &str) -> AppResult<()> {
    db.with_conn(|c| {
        let leaving = mindstream_storage_core::spaces::vault_collection(c)?.is_some();
        c.execute(
            "UPDATE spaces SET collection_uid = ?1, stoken = NULL, holds = 0 WHERE id = 'vault'",
            params![uid],
        )?;
        c.execute_batch(
            "UPDATE notes SET pushed_rev = 0, data_rev = 0 WHERE space_id = 'vault';
             UPDATE collections SET pushed_rev = 0, restored_rev = 0, restored_at = 0
               WHERE space_id = 'vault';
             UPDATE assets SET pushed_rev = 0 WHERE space_id = 'vault';
             UPDATE signatures SET pushed_rev = 0;
             UPDATE favourites SET pushed_rev = 0;",
        )?;
        // Deletions queued against the collection this device is leaving
        // name items the new one never had.
        c.execute(
            "DELETE FROM sync_items WHERE space_id = 'vault' AND (?1 OR state = 'live')",
            params![leaving],
        )?;
        Ok(())
    })?;
    log::info!("[sync] the vault is collection {uid}");
    Ok(())
}
