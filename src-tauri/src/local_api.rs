//! The settings page of the local API. What serves it is in
//! [`mindstream_host::api`].

use mindstream_host::admin::{self, Request};
use mindstream_host::api::gateway;
use mindstream_host::api_tokens::{self, Permission, Token};
use mindstream_host::sync::Vault;
use serde_json::Value;
use tauri::AppHandle;

use crate::error::CommandResult;
use crate::sync::AppVault;

/// The tokens of the open vault.
#[tauri::command]
pub async fn list_api_tokens(app: AppHandle) -> CommandResult<Vec<Token>> {
    let at = AppVault(app).directories()?;
    let mut tokens = api_tokens::list(&at.root)?;
    tokens.retain(|token| token.vault_id == at.vault_id);
    Ok(tokens)
}

/// The token's text is in the answer and nowhere else.
#[tauri::command]
pub async fn create_api_token(
    app: AppHandle,
    name: String,
    folders: Option<Vec<String>>,
    permissions: Vec<Permission>,
    expires: Option<i64>,
) -> CommandResult<Value> {
    let request = Request::CreateToken {
        name,
        folders,
        permissions,
        expires,
    };
    Ok(admin::run(&AppVault(app), request).await?)
}

#[tauri::command]
pub async fn revoke_api_token(app: AppHandle, id: String) -> CommandResult<()> {
    let at = AppVault(app).directories()?;
    Ok(api_tokens::revoke(&at.root, &id)?)
}

/// Whether the API answers on `port`, so that a port some other program has
/// does not go unnoticed.
#[tauri::command]
pub async fn local_api_answers(port: u16) -> bool {
    gateway::answers(port).await
}
