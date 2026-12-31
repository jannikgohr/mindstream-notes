# Changelog

## Unreleased
### Features
* `Account::stopped_by()` takes a `Stop`, which ends the account's requests from another thread as if the connection were lost. Not in wasm builds
* `Account::server_date()` gives the `Date` header of the newest answer
* Mindstream: `Collection::format()` reads a collection's format, and `Mindstream::raise_format()` raises it
* Mindstream: `Client::new_with_format()` names the format of the spaces a client reads and writes
* Mindstream: `ItemManager::move_items()` writes items to one collection and deletes items in others in one transaction, for moving an item between collections
* Mindstream: `CollectionManager::upload_vault()` uploads a new collection as the account's vault, which the server keeps one of
* Mindstream: `Collection::owner()` reads the username of a collection's owner, which the server sets from the account that created it
* Mindstream: `ItemManager::named_uid()` derives an item uid from a name and the collection key, `ItemManager::create_with_uid()` creates an item under it, and `Item::is_new()` says whether the server has never had an item

### Changes
* Builds for `wasm32-unknown-unknown`. There every call that reaches the server is `async` and goes through the browser's `fetch`; everywhere else it stays blocking. `maybe_async` makes the one source both. `fs_cache` is left out of wasm builds
* A custom HTTP client can no longer be plugged in: `Client::new_with_impl()` and the `http_custom_client` module are gone, and `networking` is always on
* `ItemManager::list()`, `fetch_multi()`, `fetch_updates()` and `item_revisions()` no longer fail when one item's key does not open with the collection's. That item is left out of the data and named in the response's `unreadable()`
* `Item::set_content()` on a deleted item makes it live again
* Every request names the Mindstream protocol level (`mindstream::PROTOCOL_LEVEL`, 2) and the client's format in the `Mindstream-Protocol` and `Mindstream-Format` headers. `Client::new()` names format 1.
* In a browser, requests also carry the client's name in the `Mindstream-Device` header, because Chromium does not let a page set `User-Agent`
* A refusal with status 426 and a code comes back as `Error::Refused`, like 402 and 413

## Version 0.6.1
### Features

### Fixes
* openssl: bump to address CVE-2025-3416

### Changes


## Version 0.6.0
### Features
* Added `utils::randombytes_array()` function to create fixed-sized arrays of random numbers

### Fixes
* Loosened the argument types for `ItemMetadata::set_*()` methods to allow passing `String`s directly
* Loosened the argument types for several methods to take any `IntoIterator`, not just `Iterator`
* Various documentation fixes
* Bump version of `remove_dir_all` to fix a CVE

### Changes
* Renamed `SignedInvitation::from_*()` methods to `sender_*()` to avoid confusing them with constructors.
* Renamed the `Account::is_etebase_server()` function to a method - `Client::is_server_valid()`.
* `Error` now implements `Eq`.
* Made some error messages more specific
* Most of the `test_helpers` module has been removed. This module was hidden from documentation and never
  meant for public use.
* The `user` field of `Account` has been made private. Its type (`LoginResponseUser`) was never publicly
  accessible, so no application should have had a use for it.

## Version 0.5.3
* Upgrade dependencies - ignore package lock. Upgrade to absolute latest.

## Version 0.5.2
* Upgrade dependencies

## Version 0.5.1
* Update sodiumoxide dependency (it broke API)
* Check for exact key length

## Version 0.5.0
* Implement fetch_multi for fetching multiple items by uid
* Implement prefetch, pre-upload and partial items

## Version 0.4.1
* Document all of the public APIs

## Version 0.4.0
* Relicense to BSD-3-Clause
* Improve documentation

## Version 0.3.0
* Initial version uploaded to crates.io
