//! `mindstream`: one vault, or all of them, without the app's windows. What a
//! command does is in [`mindstream_host::admin`] and [`mindstream_host::profiles`];
//! here are the words for it.

mod args;
mod logger;
mod print;
mod prompt;
mod serve;

use std::process::ExitCode;

use clap::Parser;
use mindstream_host::admin::{self, Request, SignIn};
use mindstream_host::environment::Environment;
use mindstream_host::error::{AppError, AppResult};
use mindstream_host::profiles::{self, Index, Profile};
use mindstream_host::session::{SessionStore, REASON_NO_KEYSTORE};
use mindstream_host::settings_schema;
use mindstream_host::storage_locks::VaultLock;
use mindstream_host::vault::OpenVault;
use serde_json::{json, Value};

use args::{Account, Cli, Command, SettingsCommand, ShareCommand, VaultCommand};

/// The app's, see `tauri.conf.json`: both use the same data.
const IDENTIFIER: &str = "com.jannikgohr.mindstream-notes";

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    logger::init(cli.verbose || matches!(cli.command, Command::Serve));
    let json = cli.json;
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
        AppError::Refused { reason, .. } if *reason == REASON_NO_KEYSTORE => {
            "\nOn a machine without one, keep the key in a file with --key-file <path>. \
             Whoever can read that file and the vault can use the account."
        }
        AppError::ServerRefused { reason, .. } if reason == etebase::refusal::CODE_REQUIRED => {
            "\nThe account asks for a second factor: pass its code with --code."
        }
        _ if VaultLock::is_busy_error(err) => {
            "\nClose it in the app, or stop the `mindstream serve` that has it open."
        }
        _ => "",
    };
    format!("{err}{hint}")
}

async fn run(cli: Cli) -> AppResult<()> {
    let data = dirs::data_dir()
        .ok_or_else(|| AppError::NotFound("this system names no place for app data".into()))?;
    let environment = Environment::resolve(data.join(IDENTIFIER))?;
    let json = cli.json;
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

    if let Command::Vault { command } = cli.command {
        show(vaults(&environment, command)?, print::vaults);
        return Ok(());
    }

    let index = profiles::prepare_coordinator_index(&environment.root)?;
    let profile = choose(&index, cli.vault.as_deref())?;
    let open = || OpenVault::open(&environment, &profile.id);
    match cli.command {
        Command::Vault { .. } => unreachable!("handled above"),
        Command::Serve => serve::run(open()?, &profile.name).await?,
        Command::Status => {
            let mut status = admin::run(&open()?, Request::Status).await?;
            status["vault"] = json!({ "id": profile.id, "name": profile.name });
            show(status, print::status);
        }
        Command::Login { account } => {
            let vault = open()?;
            let mut form = sign_in(account)?;
            form.password = prompt::password("Password: ")?;
            let signed_in = admin::run(&vault, Request::SignIn(copy(&form))).await;
            let signed_in = match signed_in {
                Err(AppError::ServerRefused { reason, .. })
                    if reason == etebase::refusal::CODE_REQUIRED && prompt::possible() =>
                {
                    form.code = Some(prompt::line("Code from your authenticator: ")?);
                    admin::run(&vault, Request::SignIn(form)).await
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
            show(admin::run(&vault, request).await?, print::signed_in);
        }
        Command::Logout => {
            admin::run(&open()?, Request::SignOut).await?;
        }
        Command::Sync => show(admin::run(&open()?, Request::Sync).await?, print::synced),
        Command::Share { command } => {
            let vault = open()?;
            match command {
                ShareCommand::List => {
                    show(admin::run(&vault, Request::Shares).await?, print::shares)
                }
                ShareCommand::Accept {
                    id,
                    trust_changed_key,
                } => {
                    let request = Request::AcceptShare {
                        id,
                        trust_changed_key,
                    };
                    admin::run(&vault, request).await?;
                    show(admin::run(&vault, Request::Sync).await?, print::synced);
                }
                ShareCommand::Decline { id } => {
                    admin::run(&vault, Request::DeclineShare { id }).await?;
                }
            }
        }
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
            let mut settings = admin::run(&vault, request).await?;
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
