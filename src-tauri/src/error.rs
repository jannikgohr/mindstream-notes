//! App-wide error types. Internal helpers use [`AppError`]; Tauri commands
//! return [`CommandError`] so the IPC boundary receives a structured payload
//! instead of a string rejection.

use serde::Serialize;
use std::fmt;

pub use mindstream_host::error::{AppError, AppResult};

/// A window that could not be asked or told something.
pub fn window_error(error: impl fmt::Display) -> AppError {
    AppError::InvalidArg(format!("window: {error}"))
}

/// A plugin host refusal, mapped so the frontend keeps the error code it had
/// when these checks lived in the app: an I/O failure stays `io`, a missing
/// tool or directory is `notFound`, and everything a plugin did wrong is an
/// invalid argument.
pub fn plugin_error(error: mindstream_plugin_runtime::HostError) -> AppError {
    use mindstream_plugin_runtime::HostError;
    match error {
        HostError::Io(io) => AppError::Io(io),
        HostError::Unavailable(message) => AppError::NotFound(message),
        other => AppError::InvalidArg(other.to_string()),
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CommandErrorCode {
    Database,
    Io,
    NotFound,
    InvalidArgument,
    Tauri,
    Task,
    /// The sync server said no, or could not be asked. `reason` says which.
    Refused,
    Unknown,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: CommandErrorCode,
    pub message: String,
    /// One of a fixed set of words the UI can act on and translate, where
    /// `message` is English prose for the log. Only [`Self::refused`] sets
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl CommandError {
    pub fn new(code: CommandErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            reason: None,
        }
    }

    pub fn refused(reason: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: CommandErrorCode::Refused,
            message: message.into(),
            reason: Some(reason.into()),
        }
    }

    pub fn task(message: impl Into<String>) -> Self {
        Self::new(CommandErrorCode::Task, message)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for CommandError {}

impl From<AppError> for CommandError {
    fn from(error: AppError) -> Self {
        let code = match &error {
            AppError::OverLimit { reason, message }
            | AppError::ServerRefused { reason, message } => {
                return Self::refused(reason.clone(), message.clone());
            }
            AppError::Refused { reason, message } => {
                return Self::refused(*reason, message.clone());
            }
            AppError::Db(_) => CommandErrorCode::Database,
            AppError::Io(_) => CommandErrorCode::Io,
            AppError::NotFound(_) => CommandErrorCode::NotFound,
            AppError::InvalidArg(_) => CommandErrorCode::InvalidArgument,
        };
        Self::new(code, error.to_string())
    }
}

impl From<String> for CommandError {
    fn from(message: String) -> Self {
        Self::new(CommandErrorCode::Unknown, message)
    }
}

impl From<&str> for CommandError {
    fn from(message: &str) -> Self {
        Self::new(CommandErrorCode::Unknown, message)
    }
}

impl From<tauri::Error> for CommandError {
    fn from(error: tauri::Error) -> Self {
        Self::new(CommandErrorCode::Tauri, error.to_string())
    }
}

impl From<rusqlite::Error> for CommandError {
    fn from(error: rusqlite::Error) -> Self {
        Self::new(CommandErrorCode::Database, error.to_string())
    }
}

impl From<std::io::Error> for CommandError {
    fn from(error: std::io::Error) -> Self {
        Self::new(CommandErrorCode::Io, error.to_string())
    }
}

pub type CommandResult<T> = std::result::Result<T, CommandError>;

#[cfg(test)]
mod tests {
    use super::*;
    use etebase::error::Error as ServerError;
    use mindstream_sync_core::error::from_server;

    fn over(code: &str) -> ServerError {
        ServerError::Refused {
            status: 402,
            code: code.to_string(),
            detail: "The storage of ada is full.".to_string(),
        }
    }

    #[test]
    fn plugin_host_errors_keep_their_command_codes() {
        use mindstream_plugin_runtime::HostError;
        let code = |e: HostError| CommandError::from(plugin_error(e)).code;
        assert_eq!(
            code(HostError::Io(std::io::Error::other("disk"))),
            CommandErrorCode::Io
        );
        assert_eq!(
            code(HostError::Unavailable("no tool".into())),
            CommandErrorCode::NotFound
        );
        assert_eq!(
            code(HostError::Invalid("bad".into())),
            CommandErrorCode::InvalidArgument
        );
        assert_eq!(
            code(HostError::Denied("notes.read")),
            CommandErrorCode::InvalidArgument
        );
        assert_eq!(code(HostError::Budget), CommandErrorCode::InvalidArgument);
        assert!(plugin_error(HostError::Invalid("bad path".into()))
            .to_string()
            .ends_with("bad path"));
    }

    #[test]
    fn a_write_over_a_limit_keeps_the_servers_word_up_to_the_ui() {
        let err = from_server("push notes", over("storage_full"));
        assert_eq!(err.limit(), Some("storage_full"));
        assert_eq!(err.to_string(), "push notes: The storage of ada is full.");

        let command = CommandError::from(err);
        assert_eq!(command.code, CommandErrorCode::Refused);
        assert_eq!(command.reason.as_deref(), Some("storage_full"));
        assert_eq!(command.message, "push notes: The storage of ada is full.");
    }

    #[test]
    fn any_other_server_failure_is_prose() {
        let err = from_server("push notes", ServerError::Conflict("stale".into()));
        assert_eq!(err.limit(), None);
        assert!(matches!(err, AppError::InvalidArg(_)));

        // A refusal that is not for a limit is not passed off as one.
        let refused = ServerError::Refused {
            status: 403,
            code: "storage_full".to_string(),
            detail: "no".to_string(),
        };
        assert_eq!(from_server("push notes", refused).limit(), None);

        let command = CommandError::from(AppError::NotFound("x".into()));
        assert_eq!(command.reason, None);
    }
}
