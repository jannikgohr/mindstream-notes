//! Validated recovery copies for root JSON documents. Callers hold RootLock.
//! Recovery preserves corrupt bytes before promoting a validated previous copy.
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

fn previous_path(path: &Path) -> AppResult<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| AppError::InvalidArg("document filename missing".into()))?;
    let mut name = name.to_os_string();
    name.push(".previous");
    Ok(path.with_file_name(name))
}

pub fn read_optional(path: &Path) -> AppResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Preserve the valid current document before replacing it. Invalid current
/// state cannot be overwritten by an ordinary save, even with valid new bytes.
pub fn write<E: From<AppError>>(
    path: &Path,
    raw: &[u8],
    validate: impl Fn(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    validate(raw)?;
    let previous = previous_path(path)?;
    if let Some(current) = read_optional(path)? {
        validate(&current)?;
        publish(&previous, &current)?;
    } else if previous.try_exists().map_err(AppError::from)? {
        return Err(AppError::InvalidArg(
            "root document missing; startup recovery required".into(),
        )
        .into());
    }
    Ok(publish(path, raw)?)
}

fn publish(path: &Path, raw: &[u8]) -> AppResult<()> {
    Ok(crate::atomic_file::write(path, raw)?)
}

/// The recovery validator may be stricter than the normal schema validator,
/// for example refusing an old index that references a deleted vault.
pub fn recover<E: From<AppError>>(
    path: &Path,
    validate_current: impl Fn(&[u8]) -> Result<(), E>,
    validate_previous: impl Fn(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    recover_and_parse(path, validate_current, validate_previous).map(|_| ())
}

/// Recover a root document if needed and return the parsed value from the same
/// read, avoiding a second read and parse on the healthy path.
pub fn recover_and_parse<T, E: From<AppError>>(
    path: &Path,
    parse_current: impl Fn(&[u8]) -> Result<T, E>,
    parse_previous: impl Fn(&[u8]) -> Result<T, E>,
) -> Result<Option<T>, E> {
    let current = read_optional(path)?;
    let current_error = match &current {
        Some(raw) => match parse_current(raw) {
            Ok(parsed) => return Ok(Some(parsed)),
            Err(err) => Some(err),
        },
        None => None,
    };
    let Some(previous) = read_optional(&previous_path(path)?)? else {
        return match current_error {
            Some(err) => Err(err),
            None => Ok(None),
        };
    };
    let parsed = parse_previous(&previous)?;
    if let Some(current) = current {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let quarantine = path.with_file_name(format!("{name}.corrupt-{}", uuid::Uuid::new_v4()));
        publish(&quarantine, &current)?;
    }
    publish(path, &previous)?;
    log::warn!(
        "[recovery] restored validated previous document: {}",
        path.display()
    );
    Ok(Some(parsed))
}

/// Move a journal that can never be resumed out of its active name. Its bytes
/// are retained as evidence; callers hold RootLock.
pub fn set_aside(path: &Path) -> AppResult<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| AppError::InvalidArg("document filename missing".into()))?
        .to_string_lossy();
    let target = path.with_file_name(format!("{name}.unresumable-{}", uuid::Uuid::new_v4()));
    fs::rename(path, &target)?;
    if let Some(parent) = path.parent() {
        crate::atomic_file::sync_directory(parent)?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn validate(raw: &[u8]) -> AppResult<()> {
        serde_json::from_slice::<serde_json::Value>(raw)
            .map(|_| ())
            .map_err(|err| AppError::InvalidArg(err.to_string()))
    }
    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("ms-root-doc-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn corrupt_document_is_quarantined_before_previous_copy_is_promoted() {
        let root = root();
        let path = root.join("document.json");
        write(&path, b"{\"value\":1}", validate).unwrap();
        write(&path, b"{\"value\":2}", validate).unwrap();
        fs::write(&path, b"broken original").unwrap();
        assert!(write(&path, b"{}", validate).is_err());
        recover(&path, validate, validate).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"{\"value\":1}");
        let quarantine = fs::read_dir(&root)
            .unwrap()
            .find_map(|entry| {
                let path = entry.unwrap().path();
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains(".corrupt-")
                    .then_some(path)
            })
            .unwrap();
        assert_eq!(fs::read(quarantine).unwrap(), b"broken original");
        recover(&path, validate, validate).unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_previous_copy_does_not_replace_or_reseed_missing_current() {
        let root = root();
        let path = root.join("document.json");
        fs::write(previous_path(&path).unwrap(), b"broken backup").unwrap();
        assert!(recover(&path, validate, validate).is_err());
        assert!(!path.exists());
        assert!(write(&path, b"{}", validate).is_err());
        fs::write(&path, b"broken current").unwrap();
        assert!(recover(&path, validate, validate).is_err());
        assert_eq!(fs::read(path).unwrap(), b"broken current");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn valid_current_wins_and_missing_current_recovers_without_quarantine() {
        let root = root();
        let path = root.join("document.json");
        write(&path, b"{\"value\":1}", validate).unwrap();
        write(&path, b"{\"value\":2}", validate).unwrap();
        recover(&path, validate, validate).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"{\"value\":2}");
        fs::remove_file(&path).unwrap();
        recover(&path, validate, validate).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"{\"value\":1}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recover_and_parse_parses_healthy_document_once_and_recovers_corrupt() {
        let root = root();
        let path = root.join("document.json");
        let parse = |raw: &[u8]| -> AppResult<serde_json::Value> {
            serde_json::from_slice(raw).map_err(|err| AppError::InvalidArg(err.to_string()))
        };
        assert_eq!(recover_and_parse(&path, parse, parse).unwrap(), None);

        write(&path, b"{\"value\":1}", validate).unwrap();
        write(&path, b"{\"value\":2}", validate).unwrap();
        let calls = std::cell::Cell::new(0usize);
        let value = recover_and_parse(
            &path,
            |raw| {
                calls.set(calls.get() + 1);
                parse(raw)
            },
            parse,
        )
        .unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(value, Some(serde_json::json!({"value": 2})));

        fs::write(&path, b"broken").unwrap();
        let recovered = recover_and_parse(&path, parse, parse).unwrap();
        assert_eq!(recovered, Some(serde_json::json!({"value": 1})));
        fs::remove_dir_all(root).unwrap();
    }
}
