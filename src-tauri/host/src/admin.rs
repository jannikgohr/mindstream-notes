//! What the `mindstream` program does to one vault for its owner. The
//! requests are data, so that the program can hand them to another process
//! that has the vault open. They are never open to API tokens.

use std::collections::HashMap;
use std::path::PathBuf;

use etebase::{Account, User};
use mindstream_storage_core::collections::{self, Collection};
use mindstream_sync_core::error::from_server;
use mindstream_sync_core::session::Session;
use mindstream_sync_core::sharing;
use mindstream_sync_core::sync::is_auth_error;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::api;
use crate::api_tokens::{self, NewToken, Permission, TokenFolder};
use crate::error::{AppError, AppResult};
use crate::session::{check_server, client_for, compatible_server};
use crate::settings_schema;
use crate::sync::{sync_now, News, Vault, REASON_NOT_SIGNED_IN};
use crate::ui_settings;

/// The vault already has an account.
pub const REASON_SIGNED_IN: &str = "signed_in";
/// Only the app itself signs in or out while its windows show the vault.
pub const REASON_OPEN_IN_APP: &str = "open_in_app";

/// Not `Debug`: a password must not reach a log.
#[derive(Deserialize, Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    Status,
    Sync,
    SignIn(SignIn),
    SignUp {
        #[serde(flatten)]
        account: SignIn,
        email: String,
        signup_code: Option<String>,
    },
    SignOut,
    Shares,
    AcceptShare {
        id: String,
        trust_changed_key: bool,
    },
    DeclineShare {
        id: String,
    },
    Settings,
    Set {
        id: String,
        /// `None` takes the setting back to its default.
        value: Option<Value>,
    },
    CreateToken {
        name: String,
        /// By ID or by path, as in `Projects/Agent`. `None` is the whole
        /// vault.
        folders: Option<Vec<String>>,
        permissions: Vec<Permission>,
        /// Milliseconds since the Unix epoch.
        expires: Option<i64>,
    },
    /// A call to the local API, for the whole vault.
    Notes {
        method: String,
        /// With the query.
        path: String,
        body: Value,
    },
}

#[derive(Deserialize, Serialize)]
pub struct SignIn {
    pub server_url: String,
    pub username: String,
    pub password: String,
    pub code: Option<String>,
    /// Keep the session's key in this file instead of the keystore.
    pub key_file: Option<PathBuf>,
}

pub async fn run<V: Vault>(vault: &V, request: Request) -> AppResult<Value> {
    let signs = matches!(
        request,
        Request::SignIn(_) | Request::SignUp { .. } | Request::SignOut
    );
    if signs && vault.has_windows() {
        return Err(AppError::Refused {
            reason: REASON_OPEN_IN_APP,
            message: "the app has this vault open; sign in or out there, or close it first".into(),
        });
    }
    match request {
        Request::Status => status(vault),
        Request::Sync => match sync_now(vault).await? {
            Some(report) => Ok(json!(report)),
            None => Err(AppError::InvalidArg(
                "the sync server cannot be reached".into(),
            )),
        },
        Request::SignIn(form) => {
            open_session(vault, form, |client, form| {
                let account = Account::login_with_code(
                    client,
                    &form.username,
                    &form.password,
                    form.code.as_deref(),
                );
                Ok((account.map_err(|e| from_server("sign in", e))?, None))
            })
            .await
        }
        Request::SignUp {
            account,
            email,
            signup_code,
        } => {
            open_session(vault, account, move |client, form| {
                let user = User::new(&form.username, email.trim());
                let mut with = etebase::SignupWith::new();
                if let Some(code) = &signup_code {
                    with = with.signup_code(code);
                }
                let (account, recovery_key) =
                    Account::signup_with(client, &user, &form.password, &with)
                        .map_err(|e| from_server("sign up", e))?;
                Ok((account, Some(recovery_key.to_string())))
            })
            .await
        }
        Request::SignOut => {
            let _alone = vault.scheduler().acquire_in_flight().await;
            blocking(vault, |vault| vault.session()?.sign_out(Some(vault.db()))).await?;
            Ok(Value::Null)
        }
        Request::Shares => {
            let shares = with_session(vault, |session| {
                Ok(json!({
                    "own_fingerprint": sharing::own_key_fingerprint(session.account)?,
                    "invitations": sharing::list_incoming_shares(session)?,
                }))
            });
            shares.await
        }
        Request::AcceptShare {
            id,
            trust_changed_key,
        } => {
            with_session(vault, move |session| {
                sharing::accept_share(session, &id, trust_changed_key)
            })
            .await?;
            vault.tell(News::Invitations);
            vault.scheduler().request_sync();
            Ok(Value::Null)
        }
        Request::DeclineShare { id } => {
            with_session(vault, move |session| sharing::decline_share(session, &id)).await?;
            vault.tell(News::Invitations);
            Ok(Value::Null)
        }
        Request::Settings => settings(vault),
        Request::Set { id, value } => {
            settings_schema::find(&id)?;
            let at = vault.directories()?;
            ui_settings::access(&at.root, &at.vault, Some((id, value)))?;
            vault.tell(News::Settings);
            settings(vault)
        }
        Request::CreateToken {
            name,
            folders,
            permissions,
            expires,
        } => {
            let at = vault.directories()?;
            let folders = match folders {
                Some(wanted) => Some(vault.db().with_conn(|conn| token_folders(conn, &wanted))?),
                None => None,
            };
            let new = NewToken {
                name,
                vault_id: at.vault_id,
                folders,
                permissions,
                expires,
            };
            let (token, secret) = api_tokens::create(&at.root, new)?;
            let port = api::settings_port(&ui_settings::access(&at.root, &at.vault, None)?);
            let mcp_url = format!("http://127.0.0.1:{port}{}", api::mcp::PATH);
            // As most agent programs keep a server, for the user to paste there.
            let server = json!({
                "url": mcp_url,
                "headers": { "Authorization": format!("Bearer {secret}") },
            });
            Ok(json!({
                "token": token,
                "secret": secret,
                "mcp_url": mcp_url,
                "mcp_entry": { "mcpServers": { "mindstream": server } },
            }))
        }
        Request::Notes { method, path, body } => {
            api::answer_owner(vault, &method, &path, &body).await
        }
    }
}

/// The folders named by ID or by path, none of them in the trash.
fn token_folders(conn: &Connection, wanted: &[String]) -> AppResult<Vec<TokenFolder>> {
    if wanted.is_empty() {
        return Err(AppError::InvalidArg(
            "name the folders the token is for, or give it the whole vault".into(),
        ));
    }
    let all = collections::list(conn)?;
    let by_id: HashMap<&str, &Collection> = all.iter().map(|f| (f.id.as_str(), f)).collect();
    // `None` for a folder in the trash, also by way of one above it.
    let path = |folder: &Collection| {
        let mut names = Vec::new();
        let mut next = Some(folder);
        while let Some(folder) = next {
            if folder.trashed || names.len() > all.len() {
                return None;
            }
            names.push(folder.name.as_str());
            let parent = folder.parent_collection_id.as_deref();
            next = parent.and_then(|id| by_id.get(id).copied());
        }
        names.reverse();
        Some(names.join("/"))
    };
    let paths: Vec<(&Collection, String)> =
        all.iter().filter_map(|f| Some((f, path(f)?))).collect();
    let find = |wanted: &String| {
        let named = wanted.trim_matches('/');
        let mut found = paths
            .iter()
            .filter(|(folder, path)| folder.id == *wanted || path == named);
        match (found.next(), found.next()) {
            (Some((folder, _)), None) => Ok(TokenFolder {
                id: folder.id.clone(),
                name: folder.name.clone(),
            }),
            (None, _) => Err(AppError::NotFound(format!("there is no folder {wanted:?}"))),
            _ => Err(AppError::InvalidArg(format!(
                "more than one folder is called {wanted:?}; use its ID"
            ))),
        }
    };
    wanted.iter().map(find).collect()
}

fn status(vault: &impl Vault) -> AppResult<Value> {
    let account = vault.session()?;
    let waiting = vault
        .db()
        .with_conn(mindstream_sync_core::sync::anything_to_send)?;
    let count = |table: &str| {
        vault.db().with_conn(|conn| -> AppResult<i64> {
            let sql = format!("SELECT COUNT(*) FROM {table} WHERE trashed_at IS NULL");
            Ok(conn.query_row(&sql, [], |row| row.get(0))?)
        })
    };
    Ok(json!({
        "account": account.info()?,
        // The session file without its key signs nobody in.
        "signed_in": account.exists(),
        "notes": count("notes")?,
        "folders": count("collections")?,
        "changes_to_send": waiting,
    }))
}

fn settings(vault: &impl Vault) -> AppResult<Value> {
    let at = vault.directories()?;
    let stored = ui_settings::access(&at.root, &at.vault, None)?;
    let value_of = |setting: &settings_schema::Setting| {
        let value = stored.value(&setting.id).or(setting.default.as_ref());
        (setting.id.clone(), value.cloned().unwrap_or_default())
    };
    Ok(Value::Object(
        settings_schema::all().iter().map(value_of).collect(),
    ))
}

async fn open_session<V: Vault>(
    vault: &V,
    mut form: SignIn,
    open: impl FnOnce(etebase::Client, &SignIn) -> AppResult<(Account, Option<String>)> + Send + 'static,
) -> AppResult<Value> {
    let store = vault.session()?;
    if let Some(info) = store.info()? {
        return Err(AppError::Refused {
            reason: REASON_SIGNED_IN,
            message: format!(
                "the vault is signed in as {} on {}; sign out first",
                info.username, info.server_url
            ),
        });
    }
    if form.key_file.is_none() {
        blocking(vault, |vault| vault.session()?.check_keystore()).await?;
    }
    form.username = form.username.trim().to_string();
    compatible_server(&form.server_url).await?;
    let _alone = vault.scheduler().acquire_in_flight().await;
    let (info, recovery_key) = blocking(vault, move |_| {
        let (account, recovery_key) = open(client_for(&form.server_url)?, &form)?;
        let key_file = form.key_file.as_deref();
        let info = store.store_with(&form.username, &form.server_url, &account, key_file);
        // An account that was just made is lost without this key, so the
        // caller has to see it even when the session could not be kept.
        if let (Err(err), Some(key)) = (&info, &recovery_key) {
            return Err(AppError::InvalidArg(format!(
                "the account exists now, but signing in failed: {err}. Its recovery key is {key}"
            )));
        }
        Ok((info?, recovery_key))
    })
    .await?;
    Ok(json!({ "account": info, "recovery_key": recovery_key }))
}

/// Run `task` for the signed-in account, once its server was found to speak
/// this app's protocol.
async fn with_session<V: Vault, T: Send + 'static>(
    vault: &V,
    task: impl FnOnce(&Session<'_>) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    blocking(vault, |vault| {
        let (account, started) = vault
            .session()?
            .restore()?
            .ok_or_else(|| AppError::Refused {
                reason: REASON_NOT_SIGNED_IN,
                message: "the vault is not signed in to a sync server".into(),
            })?;
        let result = check_server(&account).and_then(|()| {
            task(&Session {
                db: vault.db(),
                account: &account,
                server_url: &started.info.server_url,
                username: &started.info.username,
            })
        });
        if result.as_ref().is_err_and(is_auth_error) {
            vault.session_ended(&started);
        }
        result
    })
    .await
}

/// Off the async runtime, where the client library may make its requests.
async fn blocking<V: Vault, T: Send + 'static>(
    vault: &V,
    task: impl FnOnce(&V) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let job = vault.jobs().enter()?;
    let vault = vault.clone();
    tokio::task::spawn_blocking(move || {
        let _job = job;
        task(&vault)
    })
    .await
    .map_err(|e| AppError::InvalidArg(format!("vault task: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::{Environment, Kind};
    use crate::vault::OpenVault;

    fn vault() -> (Environment, OpenVault) {
        let root = std::env::temp_dir().join(format!("ms-admin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let environment = Environment {
            kind: Kind::Test,
            root: std::fs::canonicalize(root).unwrap(),
            credential_service: "disposable-service".into(),
        };
        let id = crate::profiles::load_or_init(&environment.root)
            .unwrap()
            .active;
        let vault = OpenVault::open(&environment, &id).unwrap();
        (environment, vault)
    }

    #[tokio::test]
    async fn a_setting_is_checked_kept_and_followed() {
        let (environment, vault) = vault();
        let set = |id: &str, value| Request::Set {
            id: id.into(),
            value,
        };
        let id = "account.syncEnabled";
        vault.follow_sync_settings().unwrap();
        assert!(vault.scheduler().is_enabled());
        let after = run(&vault, set(id, Some(json!(false)))).await.unwrap();
        assert_eq!(after[id], json!(false));
        assert!(!vault.scheduler().is_enabled());
        let after = run(&vault, set(id, None)).await.unwrap();
        assert_eq!(after[id], json!(true));
        assert!(run(&vault, set("no.such", None)).await.is_err());
        std::fs::remove_dir_all(&environment.root).ok();
    }

    #[tokio::test]
    async fn a_vault_without_an_account_says_so() {
        let (environment, vault) = vault();
        let status = run(&vault, Request::Status).await.unwrap();
        assert_eq!(status["signed_in"], json!(false));
        assert_eq!(status["account"], Value::Null);
        let refused = run(&vault, Request::Shares).await.unwrap_err();
        assert!(matches!(
            refused,
            AppError::Refused {
                reason: REASON_NOT_SIGNED_IN,
                ..
            }
        ));
        std::fs::remove_dir_all(&environment.root).ok();
    }
}
