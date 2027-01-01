use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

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
    /// Keep the vault open and in sync until stopped
    Serve,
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
}
