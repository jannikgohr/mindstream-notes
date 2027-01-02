//! The tokens other programs use the local API with. One file for all vaults
//! of the device, which holds no token itself, only its hash. Unlike the other
//! files beside it there is no recovery copy: it could bring back a token that
//! was revoked.

use std::path::{Path, PathBuf};

use etebase::utils::{randombytes, to_base64};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};
use crate::root_documents::read_optional;
use crate::storage_locks::RootLock;

pub const REASON_UNKNOWN: &str = "token_unknown";
pub const REASON_EXPIRED: &str = "token_expired";

/// Marks a token as one, for people and for programs that look for secrets.
const PREFIX: &str = "msn_";
/// `last_used` is written again after this long at the earliest.
const USED_GAP_MS: i64 = 60_000;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Read,
    Write,
    Trash,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TokenFolder {
    pub id: String,
    /// What the folder was called when the token was made.
    pub name: String,
}

/// Times are milliseconds since the Unix epoch.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Token {
    pub id: String,
    pub name: String,
    pub vault_id: String,
    /// The folders it reaches, with everything in them. `None` is the whole
    /// vault.
    pub folders: Option<Vec<TokenFolder>>,
    pub permissions: Vec<Permission>,
    pub created: i64,
    pub expires: Option<i64>,
    pub last_used: Option<i64>,
}

impl Token {
    /// What the vault's owner works with, who needs no token.
    pub(crate) fn owner(vault_id: String) -> Self {
        Self {
            id: String::new(),
            name: "mindstream".into(),
            vault_id,
            folders: None,
            permissions: vec![Permission::Read, Permission::Write, Permission::Trash],
            created: 0,
            expires: None,
            last_used: None,
        }
    }

    pub(crate) fn is_owner(&self) -> bool {
        self.id.is_empty()
    }

    pub fn may(&self, permission: Permission) -> bool {
        self.permissions.contains(&permission)
    }
}

#[derive(Deserialize, Serialize)]
struct Stored {
    /// SHA-256 of the token, in hex. Its 32 random bytes need no slower hash.
    hash: String,
    #[serde(flatten)]
    token: Token,
}

pub struct NewToken {
    pub name: String,
    pub vault_id: String,
    pub folders: Option<Vec<TokenFolder>>,
    pub permissions: Vec<Permission>,
    pub expires: Option<i64>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn hash(secret: &str) -> String {
    hex::encode(Sha256::digest(secret))
}

fn file(root: &Path) -> PathBuf {
    root.join("api-tokens.json")
}

fn read(root: &Path) -> AppResult<Vec<Stored>> {
    let Some(raw) = read_optional(&file(root))? else {
        return Ok(Vec::new());
    };
    serde_json::from_slice(&raw)
        .map_err(|err| AppError::InvalidArg(format!("api-tokens.json cannot be read: {err}")))
}

/// Callers hold the root lock.
fn write(root: &Path, tokens: &[Stored]) -> AppResult<()> {
    let raw = serde_json::to_vec_pretty(tokens)
        .map_err(|err| AppError::InvalidArg(format!("API tokens: {err}")))?;
    Ok(crate::atomic_file::write_private(&file(root), &raw)?)
}

/// Make a token. The text is not kept and cannot be shown again.
pub fn create(root: &Path, new: NewToken) -> AppResult<(Token, String)> {
    let name = new.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(AppError::InvalidArg(
            "a token needs a name of at most 100 characters".into(),
        ));
    }
    if new.permissions.is_empty() {
        return Err(AppError::InvalidArg(
            "a token needs at least one permission".into(),
        ));
    }
    let created = now();
    if new.expires.is_some_and(|expires| expires <= created) {
        return Err(AppError::InvalidArg(
            "the token would have expired already".into(),
        ));
    }
    let random = to_base64(&randombytes(32)).map_err(|e| AppError::InvalidArg(e.to_string()))?;
    let secret = format!("{PREFIX}{random}");
    let token = Token {
        id: uuid::Uuid::new_v4().simple().to_string()[..12].into(),
        name: name.into(),
        vault_id: new.vault_id,
        folders: new.folders,
        permissions: new.permissions,
        created,
        expires: new.expires,
        last_used: None,
    };
    let _lock = RootLock::acquire(root)?;
    let mut tokens = read(root)?;
    tokens.push(Stored {
        hash: hash(&secret),
        token: token.clone(),
    });
    write(root, &tokens)?;
    Ok((token, secret))
}

/// The tokens of every vault, oldest first. Those that expired stay listed
/// until somebody revokes them.
pub fn list(root: &Path) -> AppResult<Vec<Token>> {
    Ok(read(root)?.into_iter().map(|stored| stored.token).collect())
}

pub fn revoke(root: &Path, id: &str) -> AppResult<()> {
    let _lock = RootLock::acquire(root)?;
    let mut tokens = read(root)?;
    let before = tokens.len();
    tokens.retain(|stored| stored.token.id != id);
    if tokens.len() == before {
        return Err(AppError::NotFound(format!("there is no token {id}")));
    }
    write(root, &tokens)
}

/// Revoke the tokens of a vault that is being deleted. The caller holds the
/// root lock.
pub(crate) fn forget_vault(root: &Path, vault_id: &str) -> AppResult<()> {
    let mut tokens = read(root)?;
    let before = tokens.len();
    tokens.retain(|stored| stored.token.vault_id != vault_id);
    if tokens.len() == before {
        return Ok(());
    }
    write(root, &tokens)
}

/// The token `secret` is, unless it was revoked or has expired. Keeps that it
/// was used.
pub fn find(root: &Path, secret: &str) -> AppResult<Token> {
    let hash = hash(secret);
    let token = read(root)?
        .into_iter()
        .find(|stored| stored.hash == hash)
        .ok_or_else(|| AppError::Refused {
            reason: REASON_UNKNOWN,
            message: "this API token is not known here; it may have been revoked".into(),
        })?
        .token;
    let now = now();
    if token.expires.is_some_and(|expires| expires <= now) {
        return Err(AppError::Refused {
            reason: REASON_EXPIRED,
            message: "this API token has expired".into(),
        });
    }
    let fresh = |last| (0..USED_GAP_MS).contains(&(now - last));
    if !token.last_used.is_some_and(fresh) {
        if let Err(err) = used(root, &token.id, now) {
            log::warn!("[api] could not keep when a token was used: {err}");
        }
    }
    Ok(token)
}

/// Keep that the token `id` was used at `now`, unless it was revoked since.
fn used(root: &Path, id: &str, now: i64) -> AppResult<()> {
    let _lock = RootLock::acquire(root)?;
    let mut tokens = read(root)?;
    let Some(stored) = tokens.iter_mut().find(|stored| stored.token.id == id) else {
        return Ok(());
    };
    stored.token.last_used = Some(now);
    write(root, &tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("ms-tokens-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn new(vault_id: &str, expires: Option<i64>) -> NewToken {
        NewToken {
            name: " Agent ".into(),
            vault_id: vault_id.into(),
            folders: None,
            permissions: vec![Permission::Read],
            expires,
        }
    }

    fn reason(result: AppResult<Token>) -> &'static str {
        match result {
            Err(AppError::Refused { reason, .. }) => reason,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_token_works_until_it_is_revoked() {
        let root = root();
        let (token, secret) = create(&root, new("a", None)).unwrap();
        assert_eq!(token.name, "Agent");
        let raw = std::fs::read_to_string(file(&root)).unwrap();
        assert!(!raw.contains(&secret));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file(&root)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let found = find(&root, &secret).unwrap();
        assert_eq!(found.id, token.id);
        assert_eq!(found.last_used, None);
        assert!(find(&root, &secret).unwrap().last_used.is_some());

        assert_eq!(reason(find(&root, "msn_other")), REASON_UNKNOWN);
        revoke(&root, &token.id).unwrap();
        assert_eq!(reason(find(&root, &secret)), REASON_UNKNOWN);
        assert!(revoke(&root, &token.id).is_err());
        // A use that was under way does not bring it back.
        used(&root, &token.id, now()).unwrap();
        assert!(list(&root).unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_token_ends_with_its_time_and_with_its_vault() {
        let root = root();
        assert!(create(&root, new("a", Some(now() - 1))).is_err());
        let (_, secret) = create(&root, new("a", Some(now() + 60_000))).unwrap();
        let (_, other) = create(&root, new("b", None)).unwrap();
        find(&root, &secret).unwrap();
        let mut tokens = read(&root).unwrap();
        tokens[0].token.expires = Some(now() - 1);
        write(&root, &tokens).unwrap();
        assert_eq!(reason(find(&root, &secret)), REASON_EXPIRED);

        forget_vault(&root, "b").unwrap();
        assert_eq!(reason(find(&root, &other)), REASON_UNKNOWN);
        assert_eq!(list(&root).unwrap().len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_file_that_cannot_be_read_lets_nobody_in_and_is_kept() {
        let root = root();
        let (_, secret) = create(&root, new("a", None)).unwrap();
        std::fs::write(file(&root), "broken").unwrap();
        assert!(find(&root, &secret).is_err());
        assert!(create(&root, new("a", None)).is_err());
        assert_eq!(std::fs::read(file(&root)).unwrap(), b"broken");
        std::fs::remove_dir_all(root).unwrap();
    }
}
