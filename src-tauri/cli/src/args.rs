use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Mindstream Notes without its windows: open a vault, sync it, change its
/// settings.
#[derive(Parser)]
#[command(name = "mindstream", version, propagate_version = true)]
pub struct Cli {
    /// The vault, by name or ID. Without it, the one the app opens next.
    #[arg(long, global = true, env = "MINDSTREAM_VAULT")]
    pub vault: Option<String>,
    /// Print JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// Say what happens, on standard error.
    #[arg(short, long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Create, rename and delete vaults
    Vault {
        #[command(subcommand)]
        command: VaultCommand,
    },
    /// Keep the vault open and in sync until stopped, and serve the local API
    Serve {
        /// Do not serve the local API
        #[arg(long)]
        no_api: bool,
        /// Instead of the port in the settings. 0 is any that is free
        #[arg(long, conflicts_with = "no_api")]
        port: Option<u16>,
    },
    /// Show the vault's account and what waits to be sent
    Status,
    /// Sign the vault in to a sync server
    Login {
        #[command(flatten)]
        account: Account,
    },
    /// Create an account on a sync server and sign in to it
    Signup {
        #[command(flatten)]
        account: Account,
        #[arg(long)]
        email: String,
        /// A code from the server's administrator, where signup is not open
        #[arg(long)]
        signup_code: Option<String>,
    },
    /// Sign the vault out. Its notes stay on this device
    Logout,
    /// Sync once
    Sync,
    /// Answer invitations to shared folders
    Share {
        #[command(subcommand)]
        command: ShareCommand,
    },
    /// Let other programs use a vault over the local API
    Token {
        #[command(subcommand)]
        command: TokenCommand,
    },
    /// Give an AI agent tools for the notes, over the Model Context Protocol
    ///
    /// For the agent's program to start, with a token for the local API in
    /// MINDSTREAM_TOKEN. Something has to serve the vault, as the app or
    /// `mindstream serve` does.
    Mcp(Mcp),
    /// Read and change settings, by the names in the app's settings schema
    Settings {
        #[command(subcommand)]
        command: SettingsCommand,
    },
}

/// The password is asked for. From a script, pass it on standard input.
#[derive(Args)]
pub struct Account {
    /// The server's address
    #[arg(long)]
    pub server: String,
    #[arg(long)]
    pub username: String,
    /// A code from the authenticator, or a backup code
    #[arg(long)]
    pub code: Option<String>,
    /// Keep the session's key in this file instead of the system's keystore
    #[arg(long, value_name = "PATH")]
    pub key_file: Option<PathBuf>,
}

#[derive(Args)]
pub struct Mcp {
    /// Read the token from this file instead of MINDSTREAM_TOKEN
    #[arg(long, value_name = "PATH")]
    pub token_file: Option<PathBuf>,
    /// The port of the local API, if it is not 3736
    #[arg(long)]
    pub port: Option<u16>,
}

#[derive(Subcommand)]
pub enum VaultCommand {
    List,
    Create {
        name: String,
    },
    Rename {
        vault: String,
        name: String,
    },
    /// Make it the vault the app opens next
    Use {
        vault: String,
    },
    /// Delete the vault from this device
    Delete {
        vault: String,
        /// Do not ask
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum ShareCommand {
    /// List the invitations, with the digits to compare with their senders
    List,
    Accept {
        id: String,
        /// The sender's key is not the one this device knows, and the new
        /// one was checked with them
        #[arg(long)]
        trust_changed_key: bool,
    },
    Decline {
        id: String,
    },
}

#[derive(Subcommand)]
pub enum TokenCommand {
    /// List the tokens of all vaults
    List,
    /// Make a token for the vault and print it, once
    Create {
        /// What will use it
        name: String,
        /// A folder it reaches with all in it, by path (`Projects/Agent`) or
        /// ID. Can be given more than once
        #[arg(
            long = "folder",
            value_name = "FOLDER",
            required_unless_present = "whole_vault"
        )]
        folders: Vec<String>,
        /// It reaches every note
        #[arg(long, conflicts_with = "folders")]
        whole_vault: bool,
        /// What it may do
        #[arg(long, value_delimiter = ',', default_value = "read,write")]
        allow: Vec<Allow>,
        /// How long it is good for, as in 90d or 12h, or never
        #[arg(long, default_value = "365d", value_parser = lifetime)]
        expires: Lifetime,
    },
    /// Make a token useless at once
    Revoke { id: String },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Allow {
    /// Read and search notes
    Read,
    /// Create notes and folders, and with read also edit notes
    Write,
    /// Move notes to the trash
    Trash,
}

/// `None` is forever.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lifetime(pub Option<Duration>);

fn lifetime(text: &str) -> Result<Lifetime, String> {
    const HOUR: u64 = 60 * 60;
    if text == "never" {
        return Ok(Lifetime(None));
    }
    let number = text.get(..text.len().saturating_sub(1)).unwrap_or_default();
    let unit = match text.as_bytes().last() {
        Some(b'h') => HOUR,
        Some(b'd') => 24 * HOUR,
        _ => return Err("use a number with d or h, as in 90d, or never".into()),
    };
    match number.parse::<u64>() {
        Ok(count) if (1..=100_000).contains(&count) => {
            Ok(Lifetime(Some(Duration::from_secs(count * unit))))
        }
        _ => Err("use a number with d or h, as in 90d, or never".into()),
    }
}

#[derive(Subcommand)]
pub enum SettingsCommand {
    List,
    Get {
        id: String,
    },
    Set {
        id: String,
        value: String,
    },
    /// Take a setting back to its default
    Unset {
        id: String,
    },
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_consistent() {
        super::Cli::command().debug_assert();
    }

    #[test]
    fn a_lifetime_is_a_number_of_days_or_hours() {
        use super::{lifetime, Lifetime};
        let hours = |text| lifetime(text).map(|Lifetime(time)| time.map(|t| t.as_secs() / 3600));
        assert_eq!(hours("90d"), Ok(Some(90 * 24)));
        assert_eq!(hours("12h"), Ok(Some(12)));
        assert_eq!(hours("never"), Ok(None));
        for wrong in [
            "",
            "d",
            "0d",
            "-1d",
            "90",
            "1y",
            "9ä",
            "99999999999999999999d",
        ] {
            assert!(hours(wrong).is_err(), "{wrong}");
        }
    }
}
