//! OS ownership, never lock-file presence or process liveness heuristics.
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};

fn open_lock(directory: &Path, name: &str) -> AppResult<(PathBuf, File)> {
    fs::create_dir_all(directory)?;
    let directory = fs::canonicalize(directory)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(name))?;
    // std's handles are non-inheritable on Windows and close-on-exec on Unix.
    Ok((directory, file))
}

fn open_root_lock(directory: &Path) -> AppResult<File> {
    let path = directory.join(".root.lock");
    let open = || {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
    };
    match open() {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(directory)?;
            Ok(open()?)
        }
        Err(err) => Err(err.into()),
    }
}

pub struct RootLock {
    _file: File,
}

impl RootLock {
    pub fn acquire(root: &Path) -> AppResult<Self> {
        let file = open_root_lock(root)?;
        let timeout = Duration::from_secs(5);
        if !crate::file_lock::lock_within(&file, timeout, Duration::from_millis(20))? {
            return Err(AppError::InvalidArg(
                "app root is busy; retry the operation".into(),
            ));
        }
        Ok(Self { _file: file })
    }
}

/// What [`VaultLock::acquire`] says when another process holds the vault.
const BUSY: &str = "vault is already open";

pub struct VaultLock {
    pub directory: PathBuf,
    file: Arc<File>,
}

impl VaultLock {
    /// Read-only ownership probe for startup preflight. Does not create a
    /// directory/lock file or interpret deletion markers before reconciliation.
    pub fn is_owned(directory: &Path) -> AppResult<bool> {
        let file = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(directory.join(".vault.lock"))
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err.into()),
        };
        match crate::file_lock::try_lock_exclusive(&file) {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    pub fn retain_lease(&self) -> Arc<File> {
        self.file.clone()
    }
    pub fn acquire(directory: &Path) -> AppResult<Self> {
        Self::try_acquire(directory)?.ok_or_else(|| Self::busy(directory))
    }

    /// Wait up to `timeout` for the OS owner to let go. Only for the dev and
    /// e2e data-dir override, where a harness restart can start this process
    /// while the one it replaced is still exiting. Returns either way; the
    /// caller's `acquire` still refuses a vault that stayed owned.
    pub fn wait_until_released(directory: &Path, timeout: Duration) -> AppResult<()> {
        let deadline = Instant::now() + timeout;
        while Self::is_owned(directory)? && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    /// Probe ownership through the OS. None means a live lock owner, never a
    /// stale file, PID, timeout or heartbeat decision.
    pub fn try_acquire(directory: &Path) -> AppResult<Option<Self>> {
        Self::acquire_inner(directory, false)
    }

    pub fn acquire_for_delete(directory: &Path) -> AppResult<Self> {
        Self::acquire_inner(directory, true)?.ok_or_else(|| Self::busy(directory))
    }

    fn busy(directory: &Path) -> AppError {
        AppError::InvalidArg(format!("{BUSY}: {}", directory.display()))
    }

    /// Whether `error` is the refusal [`Self::acquire`] gives when another
    /// process holds the vault. It stays an invalid argument at the IPC
    /// boundary; only startup tells it apart.
    pub fn is_busy_error(error: &AppError) -> bool {
        matches!(error, AppError::InvalidArg(message) if Self::is_busy_message(message))
    }

    pub fn is_busy_message(message: &str) -> bool {
        message.starts_with(BUSY)
    }

    fn acquire_inner(directory: &Path, deleting: bool) -> AppResult<Option<Self>> {
        let (directory, file) = open_lock(directory, ".vault.lock")?;
        match crate::file_lock::try_lock_exclusive(&file) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(err)) => return Err(err.into()),
        }
        if !deleting && directory.join(".vault-deleting").try_exists()? {
            return Err(AppError::InvalidArg("vault deletion is pending".into()));
        }
        Ok(Some(Self {
            directory,
            file: Arc::new(file),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_vault_held_elsewhere_is_told_apart_from_other_failures() {
        let root = std::env::temp_dir().join(format!("ms-busy-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let owner = VaultLock::acquire(&root).unwrap();
        let refused = VaultLock::acquire(&root).err().unwrap();
        assert!(VaultLock::is_busy_error(&refused));
        drop(owner);
        assert!(!VaultLock::is_busy_error(&AppError::InvalidArg(
            "vault deletion is pending".into()
        )));
        assert!(!VaultLock::is_busy_error(&AppError::NotFound(
            "vault is already open".into()
        )));
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn preflight_probe_observes_os_ownership_without_creating_or_reconciling_files() {
        let root = std::env::temp_dir().join(format!("ms-probe-{}", uuid::Uuid::new_v4()));
        assert!(!VaultLock::is_owned(&root).unwrap());
        assert!(!root.exists());
        fs::create_dir_all(&root).unwrap();
        assert!(!VaultLock::is_owned(&root).unwrap());
        assert!(!root.join(".vault.lock").exists());
        let owner = VaultLock::acquire(&root).unwrap();
        fs::write(root.join(".vault-deleting"), b"retained journal").unwrap();
        assert!(VaultLock::is_owned(&root).unwrap());
        drop(owner);
        assert!(!VaultLock::is_owned(&root).unwrap());
        assert_eq!(
            fs::read(root.join(".vault-deleting")).unwrap(),
            b"retained journal"
        );
        assert!(root.join(".vault.lock").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn waiting_for_release_outlasts_an_exiting_owner_but_not_a_live_one() {
        let root = std::env::temp_dir().join(format!("ms-wait-{}", uuid::Uuid::new_v4()));
        let exiting = VaultLock::acquire(&root).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(exiting);
        });
        VaultLock::wait_until_released(&root, Duration::from_secs(10)).unwrap();
        releaser.join().unwrap();
        let live = VaultLock::acquire(&root).unwrap();

        let started = Instant::now();
        VaultLock::wait_until_released(&root, Duration::from_millis(100)).unwrap();
        assert!(started.elapsed() >= Duration::from_millis(100));
        assert!(VaultLock::acquire(&root).is_err());
        drop(live);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn ownership_uses_physical_directory_and_survives_stale_files() {
        let root = std::env::temp_dir().join(format!("ms-owner-{}", uuid::Uuid::new_v4()));
        let first = VaultLock::acquire(&root).unwrap();
        assert!(VaultLock::acquire(&root.join(".")).is_err());
        drop(first);
        assert!(root.join(".vault.lock").exists());
        // A child spawned by another test can briefly inherit the descriptor
        // between fork and exec, even though it is close-on-exec.
        VaultLock::wait_until_released(&root, Duration::from_secs(5)).unwrap();
        drop(VaultLock::acquire(&root).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn lock_child() {
        let Some(root) = std::env::var_os("MINDSTREAM_TEST_LOCK_ROOT") else {
            return;
        };
        let owner = VaultLock::acquire(Path::new(&root)).unwrap();
        fs::write(owner.directory.join("ready"), b"ready").unwrap();
        std::thread::sleep(Duration::from_secs(30));
    }
    #[test]
    fn killed_process_releases_ownership_without_removing_lock_file() {
        let root = std::env::temp_dir().join(format!("ms-owner-{}", uuid::Uuid::new_v4()));
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "storage_locks::tests::lock_child"])
            .env("MINDSTREAM_TEST_LOCK_ROOT", &root)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !root.join("ready").exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let ready = root.join("ready").exists();
        let rejected = ready && VaultLock::acquire(&root).is_err();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready && rejected);
        drop(VaultLock::acquire(&root).unwrap());
        assert!(root.join(".vault.lock").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn root_lock_creates_missing_dir_and_excludes_aliased_paths() {
        let root = std::env::temp_dir().join(format!("ms-root-lock-{}", uuid::Uuid::new_v4()));
        assert!(!root.exists());
        let first = RootLock::acquire(&root).unwrap();
        assert!(root.join(".root.lock").exists());
        let alias = open_root_lock(&root.join(".")).unwrap();
        assert!(matches!(
            crate::file_lock::try_lock_exclusive(&alias),
            Err(TryLockError::WouldBlock)
        ));
        drop(first);
        crate::file_lock::try_lock_exclusive(&alias).unwrap();
        drop(alias);
        drop(RootLock::acquire(&root).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
}
