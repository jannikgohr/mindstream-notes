use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Mindstream Notes without its windows: read and write notes, sync a vault,
/// change its settings.
///
/// A note is named by its ID, its title or its path, as in `Work/Plan`. With a
/// token for the local API in MINDSTREAM_TOKEN, the commands for notes and
/// folders reach what the token allows, and no vault has to be named.
#[derive(Parser)]
#[command(name = "mindstream", version, propagate_version = true)]
pub struct Cli {
    /// The vault, by name or ID. Without it, the one the app opens next.
    #[arg(long, global = true, env = "MINDSTREAM_VAULT")]
    pub vault: Option<String>,
    /// Print JSON.
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long, global = true, hide = true, value_name = "FORMAT")]
    pub format: Option<Format>,
    /// Say what happens, on standard error.
    #[arg(short, long, global = true)]
    pub verbose: bool,
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    pub fn json(&self) -> bool {
        self.json || self.format == Some(Format::Json)
    }
}

/// Other notes programs ask for JSON this way.
#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub enum Format {
    Json,
    Text,
}

#[derive(Subcommand)]
pub enum Command {
    #[command(flatten)]
    Notes(NoteCommand),
    /// The commands for notes again, for those who expect them here
    #[command(hide = true, alias = "notes")]
    Note {
        #[command(subcommand)]
        command: NoteCommand,
    },
    /// List and create folders
    #[command(alias = "folders")]
    Folder {
        #[command(subcommand)]
        command: FolderCommand,
    },
    /// Create, rename and delete vaults
    #[command(alias = "vaults")]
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
    #[command(alias = "register")]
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
    #[command(alias = "shares")]
    Share {
        #[command(subcommand)]
        command: ShareCommand,
    },
    /// Let other programs use a vault over the local API
    #[command(alias = "tokens")]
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
    #[command(alias = "config")]
    Settings {
        #[command(subcommand)]
        command: SettingsCommand,
    },
}

#[derive(Subcommand)]
pub enum NoteCommand {
    /// List notes, the last changed first
    #[command(alias = "ls")]
    List {
        #[command(flatten)]
        within: Within,
        /// How many to list, 50 if left out
        #[arg(short = 'n', long)]
        limit: Option<usize>,
        /// How many to pass over
        #[arg(long)]
        offset: Option<usize>,
    },
    /// Find notes by words in their title and text, the best match first
    #[command(alias = "find")]
    Search {
        query: String,
        #[command(flatten)]
        within: Within,
        /// How many to list, 20 if left out
        #[arg(short = 'n', long)]
        limit: Option<usize>,
    },
    /// Print a note's text. With --json, also what else there is to it
    #[command(aliases = ["show", "view", "get", "cat"])]
    Read {
        note: String,
        /// Of a PDF or a handwritten note, the first page to print
        #[arg(long, value_name = "PAGE")]
        from_page: Option<usize>,
    },
    /// Create a note
    #[command(alias = "new")]
    Create {
        #[arg(required_unless_present = "titled")]
        title: Option<String>,
        #[arg(long = "title", hide = true, conflicts_with = "title")]
        titled: Option<String>,
        #[command(flatten)]
        text: Text,
        /// The folder it goes in, by path or ID
        #[arg(long)]
        folder: Option<String>,
        /// As in `home,garden`
        #[arg(long, alias = "tag", value_delimiter = ',')]
        tags: Vec<String>,
    },
    /// Add text at the end of a note, as a new paragraph
    Append {
        note: String,
        #[command(flatten)]
        text: Text,
    },
    /// Replace a passage in a note, or its whole text, title or tags
    #[command(alias = "update")]
    Edit {
        note: String,
        /// The passage to replace, exactly as it is in the note and only once
        #[arg(
            long,
            value_name = "TEXT",
            aliases = ["old-str", "old"],
            requires = "replace",
            conflicts_with_all = ["content", "file"]
        )]
        find: Option<String>,
        /// What to put there. Empty removes the passage
        #[arg(
            long,
            value_name = "TEXT",
            aliases = ["new-str", "new"],
            requires = "find",
            allow_hyphen_values = true
        )]
        replace: Option<String>,
        #[command(flatten)]
        text: Text,
        /// Refuse a whole new text if the note changed since this revision
        #[arg(long)]
        revision: Option<i64>,
        #[arg(long)]
        title: Option<String>,
        /// All tags the note should have
        #[arg(long, value_delimiter = ',')]
        tags: Option<Vec<String>>,
    },
    /// Put an image into a note: PNG, JPEG, GIF or WebP
    #[command(aliases = ["add-image", "image"])]
    Attach {
        note: String,
        /// The image's path, or `-` for standard input
        file: PathBuf,
        /// What the image shows
        #[arg(long, alias = "description", allow_hyphen_values = true)]
        alt: Option<String>,
        /// Text of the note that the image goes below, instead of at the end
        #[arg(long, allow_hyphen_values = true)]
        after: Option<String>,
    },
    /// Make a note from a PDF file
    #[command(aliases = ["import-pdf", "pdf"])]
    AddPdf {
        /// The PDF's path, or `-` for standard input
        file: PathBuf,
        /// The file's name if left out
        #[arg(long)]
        title: Option<String>,
        /// The folder it goes in, by path or ID
        #[arg(long)]
        folder: Option<String>,
        /// As in `home,garden`
        #[arg(long, alias = "tag", value_delimiter = ',')]
        tags: Vec<String>,
    },
    /// Draw boxes and arrows as a new note
    ///
    /// The file is JSON: {"nodes": [{"id", "text", "shape", "color"}], "edges":
    /// [{"from", "to", "text", "heads", "dashed"}], "direction"}. The program
    /// places the boxes.
    #[command(aliases = ["drawing", "draw"])]
    CreateDrawing {
        title: String,
        /// The JSON, or `-` for standard input
        #[arg(long, value_name = "PATH")]
        file: PathBuf,
        /// The folder it goes in, by path or ID
        #[arg(long)]
        folder: Option<String>,
        /// As in `home,garden`
        #[arg(long, alias = "tag", value_delimiter = ',')]
        tags: Vec<String>,
    },
    /// Change a drawing
    ///
    /// The file is JSON with any of "add_nodes", "add_edges", "change":
    /// [{"id", "text", "color"}], "remove": [IDs], "arrange" and "direction".
    /// `read --json` shows the IDs.
    EditDrawing {
        note: String,
        /// The JSON, or `-` for standard input
        #[arg(long, value_name = "PATH")]
        file: PathBuf,
    },
    /// Save an image of a note as a file, or how a drawing or a page of a PDF
    /// or a handwritten note looks
    SaveImage {
        note: String,
        /// The image's ID, which the note's text has after `asset:mindstream/`
        #[arg(required_unless_present = "page")]
        image: Option<String>,
        /// Which page of a PDF or a handwritten note. A drawing is page 1
        #[arg(long, conflicts_with = "image")]
        page: Option<usize>,
        /// Where to save it
        #[arg(short, long, value_name = "PATH")]
        output: PathBuf,
    },
    /// Move a note to another folder, by path or ID. `/` is the top of the
    /// vault
    #[command(alias = "mv")]
    Move {
        note: String,
        #[arg(required_unless_present = "to")]
        folder: Option<String>,
        #[arg(long, alias = "folder", hide = true, conflicts_with = "folder")]
        to: Option<String>,
    },
    /// Give a note another title
    Rename { note: String, title: String },
    /// Move a note to the trash, where it can be restored in the app
    #[command(aliases = ["trash", "rm"])]
    Delete { note: String },
}

#[derive(Args)]
pub struct Within {
    /// Only in this folder and the folders in it, by path or ID
    #[arg(long)]
    pub folder: Option<String>,
    /// Only with this tag or a tag below it
    #[arg(long)]
    pub tag: Option<String>,
}

#[derive(Args)]
pub struct Text {
    /// The text, in Markdown
    #[arg(
        long,
        value_name = "MARKDOWN",
        alias = "body",
        allow_hyphen_values = true
    )]
    pub content: Option<String>,
    /// Take the text from this file, or from standard input if it is `-`
    #[arg(
        long,
        value_name = "PATH",
        aliases = ["content-file", "body-file"],
        conflicts_with = "content"
    )]
    pub file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum FolderCommand {
    #[command(alias = "ls")]
    List,
    /// Create a folder, as in `Projects` or, in one there is, `Projects/Garden`
    #[command(alias = "new")]
    Create { path: String },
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
    #[command(alias = "ls")]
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
        // The server makes these, and some start with a dash.
        #[arg(allow_hyphen_values = true)]
        id: String,
        /// The sender's key is not the one this device knows, and the new
        /// one was checked with them
        #[arg(long)]
        trust_changed_key: bool,
    },
    Decline {
        #[arg(allow_hyphen_values = true)]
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
    use clap::{CommandFactory, Parser};

    use super::{Cli, Command, ShareCommand};

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn an_invitation_whose_id_starts_with_a_dash_can_be_answered() {
        for id in ["-qs0n-5RLLaM", "-v0n5", "--x_7"] {
            for line in [
                &["accept", id][..],
                &["accept", id, "--trust-changed-key"],
                &["accept", "--trust-changed-key", id],
                &["decline", id],
            ] {
                let args = ["mindstream", "share"].iter().chain(line);
                let Command::Share { command } = Cli::try_parse_from(args).unwrap().command else {
                    panic!("{line:?}");
                };
                let (ShareCommand::Accept { id: given, .. } | ShareCommand::Decline { id: given }) =
                    command
                else {
                    panic!("{line:?}");
                };
                assert_eq!(given, id);
            }
        }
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
