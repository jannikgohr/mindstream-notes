//! The storage core's error, and how a failed call to the sync server
//! becomes one.

use std::fmt;

pub use mindstream_storage_core::error::{AppError, AppResult};

use crate::server::{REASON_SERVER_FAILED, REASON_TOO_LARGE_FOR_SERVER, REASON_UNREACHABLE};

/// A call to the sync server that failed, as an error the UI can act on.
/// `doing` names the attempt for the log and for a message nobody
/// translated. Every server error goes through here.
///
/// The server's own refusal keeps its code. A limit of the plan becomes
/// [`AppError::OverLimit`], and so does a body too large for the server or
/// a proxy in front of it to take, as `too_large_for_server`, so a push
/// goes on without it. A session the server ended is `authentication_failed`,
/// see `sync::is_auth_error`. A status the server did not mean to send is
/// `server_failed`, and not reaching it is `unreachable`. Anything else is
/// prose for the log.
pub fn from_server(doing: impl fmt::Display, err: etebase::error::Error) -> AppError {
    use etebase::error::Error;
    use etebase::refusal::limit;

    let message = format!("{doing}: {err}");
    if let Some(reason) = limit(&err) {
        return AppError::OverLimit {
            reason: reason.to_string(),
            message,
        };
    }
    match err {
        Error::Refused {
            status: 413, code, ..
        } if code == "bad_request" => AppError::OverLimit {
            reason: REASON_TOO_LARGE_FOR_SERVER.to_string(),
            message,
        },
        Error::TooLarge(_) => AppError::OverLimit {
            reason: REASON_TOO_LARGE_FOR_SERVER.to_string(),
            message,
        },
        Error::Refused { code, .. } => AppError::ServerRefused {
            reason: code,
            message,
        },
        // Etebase's own calls drop the code of a 401. Of the server's codes
        // only a session that is over reaches them.
        Error::Unauthorized(_) => AppError::ServerRefused {
            reason: etebase::refusal::SESSION_ENDED.to_string(),
            message,
        },
        Error::Connection(_) => AppError::Refused {
            reason: REASON_UNREACHABLE,
            message,
        },
        Error::Http(_) | Error::ServerError(_) | Error::TemporaryServerError(_) => {
            AppError::Refused {
                reason: REASON_SERVER_FAILED,
                message,
            }
        }
        _ => AppError::InvalidArg(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use etebase::error::Error;

    fn refused(status: u16, code: &str) -> Error {
        Error::Refused {
            status,
            code: code.to_string(),
            detail: "no".to_string(),
        }
    }

    #[test]
    fn each_kind_of_server_failure_reaches_the_ui_as_its_own() {
        // A body past the server's limit, or a proxy's in front of it: too
        // large to go up, and the push goes on without it. No plan's limit.
        let large = from_server("push notes", refused(413, "bad_request"));
        assert_eq!(large.limit(), Some(REASON_TOO_LARGE_FOR_SERVER));
        let proxy = from_server("push notes", Error::TooLarge("413".into()));
        assert_eq!(proxy.limit(), Some(REASON_TOO_LARGE_FOR_SERVER));
        // A plan's limit on one item keeps its own word.
        let plan = from_server("push notes", refused(402, etebase::refusal::ITEM_TOO_LARGE));
        assert_eq!(plan.limit(), Some(etebase::refusal::ITEM_TOO_LARGE));
        // The server's own refusal keeps its code.
        let used = from_server("join by the invite link", refused(410, "link_used"));
        assert!(
            matches!(&used, AppError::ServerRefused { reason, .. } if reason == "link_used"),
            "{used:?}"
        );
        let less = from_server("pull", refused(413, etebase::refusal::TOO_MUCH_AT_ONCE));
        assert!(
            matches!(&less, AppError::ServerRefused { reason, .. } if reason == etebase::refusal::TOO_MUCH_AT_ONCE),
            "{less:?}"
        );
        // A status the server did not mean to send, from a proxy in front of
        // it or its own failure, is not the caller's fault.
        for status in [
            Error::Http("HTTP error 403! Code: 'null'. Detail: 'null'".into()),
            Error::ServerError("Internal server error".into()),
            Error::TemporaryServerError("Bad gateway".into()),
        ] {
            let err = from_server("make an invite link", status);
            assert!(
                matches!(
                    err,
                    AppError::Refused {
                        reason: REASON_SERVER_FAILED,
                        ..
                    }
                ),
                "{err:?}"
            );
            assert!(
                err.to_string().starts_with("make an invite link: "),
                "{err}"
            );
        }
        // A 401 of a call that keeps no code: the session is over.
        let ended = from_server("list vault", Error::Unauthorized("Invalid token.".into()));
        assert!(
            matches!(&ended, AppError::ServerRefused { reason, .. } if reason == etebase::refusal::SESSION_ENDED),
            "{ended:?}"
        );
        let down = from_server("make an invite link", Error::Connection("reset".into()));
        assert!(
            matches!(
                down,
                AppError::Refused {
                    reason: REASON_UNREACHABLE,
                    ..
                }
            ),
            "{down:?}"
        );
    }
}
