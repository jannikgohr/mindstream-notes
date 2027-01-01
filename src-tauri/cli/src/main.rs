//! `mindstream`: one vault, or all of them, without the app's windows. What a
//! command does is in [`mindstream_host::admin`] and [`mindstream_host::profiles`];
//! here are the words for it.

mod args;
mod logger;
mod mcp;
mod notes;
mod print;
mod prompt;
mod serve;

use std::path::Path;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Parser;
use mindstream_host::admin::{self, Request, SignIn};
use mindstream_host::api::endpoint::{self, Endpoint};
use mindstream_host::api::Options;
use mindstream_host::api_tokens::{self, Permission, Token};
use mindstream_host::environment::Environment;
use mindstream_host::error::{AppError, AppResult};
use mindstream_host::profiles::{self, Index, Profile};
use mindstream_host::session::{SessionStore, REASON_NO_KEYSTORE};
use mindstream_host::settings_schema;
use mindstream_host::storage_locks::VaultLock;
use mindstream_host::vault::OpenVault;
use serde_json::{json, Value};

use notes::Api;

use args::{
    Account, Allow, Cli, Command, SettingsCommand, ShareCommand, TokenCommand, VaultCommand,
};

/// The app's, see `tauri.conf.json`: both use the same data.
const IDENTIFIER: &str = "com.jannikgohr.mindstream-notes";

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    logger::init(cli.verbose || matches!(cli.command, Command::Serve { .. }));
    let json = cli.json();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if json {
                eprintln!("{}", json!({ "error": print::error(&err) }));
            } else {
                eprintln!("error: {}", explain(&err));
            }
            ExitCode::FAILURE
        }
    }
}

/// The error, and what to do about it where this program knows.
fn explain(err: &AppError) -> String {
    let hint = match err {
        AppError::Refused { reason, .. } => hint(reason),
        AppError::ServerRefused { reason, .. } => hint(reason),
        _ if VaultLock::is_busy_error(err) => {
            "\nTurn on the local API in the app's settings to use the vault from here while it \
             is open, or close it there."
        }
        _ => "",
    };
    format!("{err}{hint}")
}

fn hint(reason: &str) -> &'static str {
    match reason {
        REASON_NO_KEYSTORE => {
            "\nOn a machine without one, keep the key in a file with --key-file <path>. \
             Whoever can read that file and the vault can use the account."
        }
        etebase::refusal::CODE_REQUIRED => {
            "\nThe account asks for a second factor: pass its code with --code."
        }
        _ => "",
    }
}

/// The vault, opened here or by another process that answers for it.
enum Vault {
    Here(Box<OpenVault>),
    Elsewhere(Endpoint),
}

impl Vault {
    fn reach(environment: &Environment, id: &str) -> AppResult<Self> {
        match OpenVault::open(environment, id) {
            Ok(vault) => Ok(Self::Here(Box::new(vault))),
            Err(err) if VaultLock::is_busy_error(&err) => {
                let directory = profiles::profile_dir(&environment.root, id);
                endpoint::of(&directory)?.map(Self::Elsewhere).ok_or(err)
            }
            Err(err) => Err(err),
        }
    }

    async fn run(&self, request: Request) -> AppResult<Value> {
        match self {
            Self::Here(vault) => admin::run(vault.as_ref(), request).await,
            Self::Elsewhere(endpoint) => endpoint::ask(endpoint, &request).await,
        }
    }
}

async fn run(cli: Cli) -> AppResult<()> {
    let cli = match cli.command {
        Command::Mcp(options) => return mcp::run(options).await,
        command => Cli { command, ..cli },
    };
    let json = cli.json();
    let show = |value: Value, text: fn(&Value) -> String| {
        let text = if json {
            serde_json::to_string_pretty(&value).unwrap_or_default()
        } else {
            text(&value)
        };
        if !text.is_empty() {
            println!("{text}");
        }
    };
    if matches!(
        cli.command,
        Command::Notes(_) | Command::Note { .. } | Command::Folder { .. }
    ) {
        if let Some(api) = Api::by_token()? {
            let (answer, text) = notes(&api, cli.command).await?;
            show(answer, text);
            return Ok(());
        }
    }
    let data = dirs::data_dir()
        .ok_or_else(|| AppError::NotFound("this system names no place for app data".into()))?;
    let environment = Environment::resolve(data.join(IDENTIFIER))?;
    if let Command::Vault { command } = cli.command {
        show(vaults(&environment, command)?, print::vaults);
        return Ok(());
    }

    let index = profiles::prepare_coordinator_index(&environment.root)?;
    let profile = choose(&index, cli.vault.as_deref())?;
    let open = || Vault::reach(&environment, &profile.id);
    match cli.command {
        Command::Vault { .. } | Command::Mcp(_) => unreachable!("handled above"),
        command @ (Command::Notes(_) | Command::Note { .. } | Command::Folder { .. }) => {
            let (answer, text) = notes(&Api::Owner(open()?), command).await?;
            show(answer, text);
        }
        Command::Serve { no_api, port } => {
            let vault = OpenVault::open(&environment, &profile.id)?;
            let api = (!no_api).then_some(Options { always: true, port });
            serve::run(vault, &profile.name, api).await?
        }
        Command::Status => {
            let mut status = open()?.run(Request::Status).await?;
            status["vault"] = json!({ "id": profile.id, "name": profile.name });
            show(status, print::status);
        }
        Command::Login { account } => {
            let vault = open()?;
            let mut form = sign_in(account)?;
            form.password = prompt::password("Password: ")?;
            let signed_in = vault.run(Request::SignIn(copy(&form))).await;
            let signed_in = match signed_in {
                Err(AppError::ServerRefused { reason, .. })
                    if reason == etebase::refusal::CODE_REQUIRED && prompt::possible() =>
                {
                    form.code = Some(prompt::line("Code from your authenticator: ")?);
                    vault.run(Request::SignIn(form)).await
                }
                other => other,
            };
            show(signed_in?, print::signed_in);
        }
        Command::Signup {
            account,
            email,
            signup_code,
        } => {
            let vault = open()?;
            let mut account = sign_in(account)?;
            account.password = prompt::new_password()?;
            let request = Request::SignUp {
                account,
                email,
                signup_code,
            };
            show(vault.run(request).await?, print::signed_in);
        }
        Command::Logout => {
            open()?.run(Request::SignOut).await?;
        }
        Command::Sync => show(open()?.run(Request::Sync).await?, print::synced),
        Command::Share { command } => {
            let vault = open()?;
            match command {
                ShareCommand::List => show(vault.run(Request::Shares).await?, print::shares),
                ShareCommand::Accept {
                    id,
                    trust_changed_key,
                } => {
                    let request = Request::AcceptShare {
                        id,
                        trust_changed_key,
                    };
                    vault.run(request).await?;
                    show(vault.run(Request::Sync).await?, print::synced);
                }
                ShareCommand::Decline { id } => {
                    vault.run(Request::DeclineShare { id }).await?;
                }
            }
        }
        Command::Token { command } => match command {
            TokenCommand::List => show(tokens(&environment.root)?, print::tokens),
            TokenCommand::Create {
                name,
                folders,
                whole_vault,
                allow,
                expires,
            } => {
                let permission = |allow: &Allow| match allow {
                    Allow::Read => Permission::Read,
                    Allow::Write => Permission::Write,
                    Allow::Trash => Permission::Trash,
                };
                let until = |time| SystemTime::now() + time;
                let since_epoch = |time: SystemTime| time.duration_since(UNIX_EPOCH).ok();
                let request = Request::CreateToken {
                    name,
                    folders: (!whole_vault).then_some(folders),
                    permissions: allow.iter().map(permission).collect(),
                    expires: expires
                        .0
                        .map(until)
                        .and_then(since_epoch)
                        .map(|time| time.as_millis() as i64),
                };
                let mut made = open()?.run(request).await?;
                made["token"]["vault"] = json!(profile.name);
                show(made, print::new_token);
            }
            TokenCommand::Revoke { id } => api_tokens::revoke(&environment.root, &id)?,
        },
        Command::Settings { command } => {
            let vault = open()?;
            let request = match &command {
                SettingsCommand::List | SettingsCommand::Get { .. } => Request::Settings,
                SettingsCommand::Set { id, value } => Request::Set {
                    id: id.clone(),
                    value: Some(settings_schema::find(id)?.parse(value)?),
                },
                SettingsCommand::Unset { id } => Request::Set {
                    id: id.clone(),
                    value: None,
                },
            };
            let mut settings = vault.run(request).await?;
            match command {
                SettingsCommand::List => show(settings, print::settings),
                SettingsCommand::Get { id }
                | SettingsCommand::Set { id, .. }
                | SettingsCommand::Unset { id } => {
                    settings_schema::find(&id)?;
                    show(settings[&id].take(), print::plain);
                }
            }
        }
    }
    Ok(())
}

async fn notes(api: &Api, command: Command) -> AppResult<(Value, fn(&Value) -> String)> {
    match command {
        Command::Notes(command) | Command::Note { command } => api.notes(command).await,
        Command::Folder { command } => api.folders(command).await,
        _ => unreachable!("not about notes"),
    }
}

/// The tokens of every vault, each with its vault's name.
fn tokens(root: &Path) -> AppResult<Value> {
    let index = profiles::load_or_init(root)?;
    let named = |token: Token| {
        let vault = index.profiles.iter().find(|p| p.id == token.vault_id);
        let mut shown = json!(token);
        shown["vault"] = json!(vault.map(|vault| &vault.name));
        shown
    };
    let tokens: Vec<_> = api_tokens::list(root)?.into_iter().map(named).collect();
    Ok(json!({ "tokens": tokens }))
}

/// The vault meant by an ID or a name, or the one the app opens next.
fn choose<'a>(index: &'a Index, wanted: Option<&str>) -> AppResult<&'a Profile> {
    let wanted = wanted.unwrap_or(&index.active);
    if let Some(profile) = index.profiles.iter().find(|profile| profile.id == wanted) {
        return Ok(profile);
    }
    let mut named = index.profiles.iter().filter(|p| p.name == wanted);
    match (named.next(), named.next()) {
        (Some(profile), None) => Ok(profile),
        (Some(_), Some(_)) => Err(AppError::InvalidArg(format!(
            "more than one vault is called {wanted:?}; use its ID from `mindstream vault list`"
        ))),
        _ => Err(AppError::NotFound(format!("there is no vault {wanted:?}"))),
    }
}

fn vaults(environment: &Environment, command: VaultCommand) -> AppResult<Value> {
    let root = &environment.root;
    let index = profiles::prepare_coordinator_index(root)?;
    match command {
        VaultCommand::List => {}
        VaultCommand::Create { name } => {
            profiles::add_profile(root, &name)?;
        }
        VaultCommand::Rename { vault, name } => {
            profiles::set_name(root, &choose(&index, Some(&vault))?.id, &name)?;
        }
        VaultCommand::Use { vault } => {
            profiles::set_active(root, &choose(&index, Some(&vault))?.id)?;
        }
        VaultCommand::Delete { vault, yes } => {
            let profile = choose(&index, Some(&vault))?;
            if !yes {
                prompt::confirm(&format!(
                    "Delete the vault {:?} and all notes in it from this device?",
                    profile.name
                ))?;
            }
            let directory = profiles::profile_dir(root, &profile.id);
            let store = SessionStore::new(&directory, &profile.id, &environment.credential_service);
            let key = store.key();
            profiles::delete(root, &profile.id, &index.active)?;
            if let Ok(key) = key {
                key.delete();
            }
        }
    }
    let index = profiles::load_or_init(root)?;
    Ok(json!({ "active": index.active, "vaults": index.profiles }))
}

fn sign_in(account: Account) -> AppResult<SignIn> {
    Ok(SignIn {
        server_url: account.server,
        username: account.username,
        password: String::new(),
        code: account.code,
        key_file: account.key_file.map(std::path::absolute).transpose()?,
    })
}

/// A sign-in that is asked for a code is made again with one.
fn copy(form: &SignIn) -> SignIn {
    SignIn {
        server_url: form.server_url.clone(),
        username: form.username.clone(),
        password: form.password.clone(),
        code: form.code.clone(),
        key_file: form.key_file.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_is_found_by_id_then_by_a_name_that_is_its_own() {
        let profile = |id: &str, name: &str| Profile {
            id: id.into(),
            name: name.into(),
            created_at: String::new(),
            color: None,
        };
        let index = Index {
            active: "default".into(),
            profiles: vec![
                profile("default", "Home"),
                profile("a1", "Agent"),
                profile("b2", "Twice"),
                profile("c3", "Twice"),
                profile("d4", "a1"),
            ],
        };
        let id = |wanted| choose(&index, wanted).map(|profile| profile.id.as_str());
        assert_eq!(id(None).unwrap(), "default");
        assert_eq!(id(Some("Agent")).unwrap(), "a1");
        assert_eq!(id(Some("a1")).unwrap(), "a1");
        assert!(id(Some("Twice")).is_err());
        assert!(id(Some("Nobody")).is_err());
    }
}
