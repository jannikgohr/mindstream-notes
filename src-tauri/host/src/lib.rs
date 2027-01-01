//! What it takes to open a vault on a device: where the data is, who owns a
//! vault, its settings, the signed-in session and the sync schedule. The app
//! adds its windows on top, the `mindstream` program runs without any.

pub mod admin;
pub mod atomic_file;
pub mod db;
pub mod environment;
pub mod error;
pub mod file_lock;
pub mod keyring;
pub mod profiles;
pub mod root_documents;
pub mod session;
pub mod settings_schema;
pub mod storage_locks;
pub mod sync;
pub mod ui_settings;
pub mod vault;
pub mod vault_jobs;
