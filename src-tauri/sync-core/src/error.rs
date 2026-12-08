//! The storage core's error, and how a failed call to the sync server
//! becomes one.

use std::fmt;

pub use mindstream_storage_core::error::{AppError, AppResult};

/// A call to the sync server that failed. `doing` names the attempt.
///
/// A write that went over a limit keeps the server's word for the limit,
/// because the app says something different for each. Any other failure is
/// prose for the log.
pub fn from_server(doing: impl fmt::Display, err: etebase::error::Error) -> AppError {
    match etebase::refusal::limit(&err) {
        Some(reason) => AppError::OverLimit {
            reason: reason.to_string(),
            message: format!("{doing}: {err}"),
        },
        None => AppError::InvalidArg(format!("{doing}: {err}")),
    }
}
