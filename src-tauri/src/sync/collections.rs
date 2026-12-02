//! Finding the Etebase Collection that is the vault, or making it.
//!
//! The server keeps one vault per account and refuses a second, also when
//! two new devices make theirs at the same moment. The device it refuses
//! uses the vault that is there.

use super::*;

/// What [`ensure_vault`] asks of the server: the collection manager, or a
/// stand-in in tests.
pub(super) trait VaultServer {
    type Collection: Clone;
    fn uid(collection: &Self::Collection) -> &str;
    fn usable(collection: &Self::Collection) -> bool;
    fn fetch(&self, uid: &str) -> AppResult<Self::Collection>;
    fn list(&self) -> AppResult<Vec<Self::Collection>>;
    /// Make the vault. `None` when the server has one for the account
    /// already.
    fn create(&self) -> AppResult<Option<Self::Collection>>;
}

impl VaultServer for CollectionManager {
    type Collection = Collection;

    fn uid(collection: &Collection) -> &str {
        collection.uid()
    }

    fn usable(collection: &Collection) -> bool {
        usable_vault_collection(&VaultCollectionCandidate::from(collection))
    }

    fn fetch(&self, uid: &str) -> AppResult<Collection> {
        CollectionManager::fetch(self, uid, None)
            .map_err(|e| AppError::InvalidArg(format!("fetch {COLLECTION_TYPE_VAULT}: {e}")))
    }

    fn list(&self) -> AppResult<Vec<Collection>> {
        Ok(CollectionManager::list(self, COLLECTION_TYPE_VAULT, None)
            .map_err(|e| AppError::InvalidArg(format!("list {COLLECTION_TYPE_VAULT}: {e}")))?
            .data()
            .to_vec())
    }

    fn create(&self) -> AppResult<Option<Collection>> {
        let mut meta = ItemMetadata::new();
        meta.set_name(Some("Mindstream Notes"))
            .set_mtime(Some(now_unix_ms()));
        let col = CollectionManager::create(self, COLLECTION_TYPE_VAULT, &meta, &[])
            .map_err(|e| AppError::InvalidArg(format!("create {COLLECTION_TYPE_VAULT}: {e}")))?;
        match self.upload_vault(&col) {
            Ok(()) => Ok(Some(col)),
            Err(EtebaseError::Conflict(detail)) => {
                log::info!("[sync] the server has a vault for this account already ({detail})");
                Ok(None)
            }
            Err(e) => Err(AppError::InvalidArg(format!(
                "upload {COLLECTION_TYPE_VAULT}: {e}"
            ))),
        }
    }
}

/// The account's vault collection: the one this device uses, or else the
/// one the server has, or else a new one.
///
/// A cached vault that the opening list of the sync has, or that fetches, is
/// used as it is. `listed` is what that list returned for the vault's type.
pub(super) fn ensure_vault<S: VaultServer>(
    db: &Db,
    server: &S,
    listed: &[S::Collection],
) -> AppResult<S::Collection> {
    let cached = db.with_conn(|c| Ok(mindstream_storage_core::spaces::vault_collection(c)?))?;
    if let Some(uid) = &cached {
        let known = listed
            .iter()
            .find(|col| S::uid(col) == uid.as_str())
            .cloned()
            .map(Ok)
            .unwrap_or_else(|| server.fetch(uid));
        match known {
            Ok(col) if S::usable(&col) => return Ok(col),
            Ok(_) => log::warn!("[sync] the vault collection {uid} cannot be used any more"),
            Err(e) => log::warn!("[sync] the vault collection {uid} cannot be fetched: {e}"),
        }
    }

    let existing = |server: &S| -> AppResult<Option<S::Collection>> {
        Ok(server.list()?.into_iter().find(|col| S::usable(col)))
    };
    let vault = match existing(server)? {
        Some(vault) => vault,
        None => match server.create()? {
            Some(vault) => vault,
            // Another device of the account made the vault since the list.
            None => existing(server)?.ok_or_else(|| {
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
/// clearing its item uid and etag and marking it dirty. The collection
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
            "UPDATE notes SET dirty = 1, etebase_uid = NULL, etebase_etag = NULL
              WHERE space_id = 'vault';
             UPDATE collections SET dirty = 1, etebase_uid = NULL, etebase_etag = NULL
              WHERE space_id = 'vault';
             UPDATE assets SET dirty = 1, etebase_uid = NULL, etebase_etag = NULL
              WHERE space_id = 'vault';
             UPDATE signatures SET dirty = 1, etebase_uid = NULL, etebase_etag = NULL;",
        )?;
        // Deletions queued against the collection this device is leaving
        // name items the new one never had. Signed in again, it leaves none:
        // a move it has not sent still starts from an item of the vault.
        if leaving {
            c.execute("DELETE FROM tombstones WHERE space_id = 'vault'", [])?;
        }
        Ok(())
    })?;
    log::info!("[sync] the vault is collection {uid}");
    Ok(())
}
