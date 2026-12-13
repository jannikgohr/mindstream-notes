// SPDX-FileCopyrightText: © 2020 Etebase Authors
// SPDX-License-Identifier: LGPL-2.1-only

use std::error;
use std::fmt;

/// A short-hand version of a [`std::result::Result`] that always returns an Etebase [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

/// The error type returned from the Etebase API
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A generic error
    Generic(String),
    /// An error with parsing the a URL (e.g. from the server URL)
    UrlParse(String),
    /// An error related to msgpack serialization and de-serialization
    MsgPack(String),
    /// A programming error that indicates the developers are using the API wrong
    ProgrammingError(&'static str),
    /// An attempt to fetch the content of an item that doesn't have the content yet
    MissingContent(&'static str),
    /// An issue with the padding of the encrypted content
    Padding(&'static str),
    /// An issue with the Base64 decoding
    Base64(&'static str),
    /// An issue with the encryption
    Encryption(&'static str),
    /// An authorization issue from the server
    Unauthorized(String),
    /// A conflict issue returned from the server, e.g. if a transaction failed
    Conflict(Conflict),
    /// The operation was not allowed due to permissions
    PermissionDenied(String),
    /// The requested resource was not found
    NotFound(String),

    /// There was an issue with the connection (e.g. DNS lookup)
    Connection(String),
    /// There was an temporary server error (e.g. maintenance, or gateway issues)
    TemporaryServerError(String),
    /// There was a server error when processing the request (usually a bug in the server)
    ServerError(String),
    /// A generic error with the server request
    Http(String),
    /// The request body was larger than something on the way takes, said
    /// without the server's code: a proxy in front of it, most likely.
    TooLarge(String),
    /// A Mindstream server refused, and gave its reason as a code a program
    /// can act on. The Mindstream calls return this for every refusal. The
    /// Etebase ones keep the variants above, except for a write that would
    /// go over a limit, see `mindstream::refusal::limit`, and an answer that
    /// would not fit, see `mindstream::refusal::TOO_MUCH_AT_ONCE`, and one
    /// that says which side needs updating (status 426).
    Refused {
        /// The HTTP status of the answer
        status: u16,
        /// The reason, one of the server's fixed set
        code: String,
        /// The same in words, for a person
        detail: String,
    },
}

/// What the server said of a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The server's words
    pub detail: String,
    /// The items whose revision on the server is not the one the request
    /// named. Empty when the server did not say, and nothing was stored
    /// either way.
    pub items: Vec<String>,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.detail.fmt(f)?;
        if !self.items.is_empty() {
            write!(f, " ({})", self.items.join(", "))?;
        }
        Ok(())
    }
}

impl From<&str> for Conflict {
    fn from(detail: &str) -> Self {
        Self {
            detail: detail.to_string(),
            items: Vec::new(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Generic(s) => s.fmt(f),
            Error::UrlParse(s) => s.fmt(f),
            Error::MsgPack(s) => s.fmt(f),
            Error::ProgrammingError(s) => s.fmt(f),
            Error::MissingContent(s) => s.fmt(f),
            Error::Padding(s) => s.fmt(f),
            Error::Base64(s) => s.fmt(f),
            Error::Encryption(s) => s.fmt(f),
            Error::PermissionDenied(s) => s.fmt(f),
            Error::NotFound(s) => s.fmt(f),
            Error::Unauthorized(s) => s.fmt(f),
            Error::Conflict(s) => s.fmt(f),

            Error::Connection(s) => s.fmt(f),
            Error::TemporaryServerError(s) => s.fmt(f),
            Error::ServerError(s) => s.fmt(f),
            Error::Http(s) => s.fmt(f),
            Error::TooLarge(s) => s.fmt(f),
            Error::Refused { detail, .. } => detail.fmt(f),
        }
    }
}

impl From<Error> for String {
    fn from(err: Error) -> String {
        err.to_string()
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        None
    }
}

impl From<String> for Error {
    fn from(err: String) -> Error {
        Error::Generic(err)
    }
}

impl From<url::ParseError> for Error {
    fn from(err: url::ParseError) -> Error {
        Error::UrlParse(err.to_string())
    }
}

#[allow(clippy::incompatible_msrv)]
impl From<std::ffi::NulError> for Error {
    fn from(err: std::ffi::NulError) -> Error {
        Error::Generic(err.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Error {
        Error::UrlParse(err.to_string())
    }
}

impl From<rmp_serde::encode::Error> for Error {
    fn from(err: rmp_serde::encode::Error) -> Error {
        Error::MsgPack(err.to_string())
    }
}

impl From<rmp_serde::decode::Error> for Error {
    fn from(err: rmp_serde::decode::Error) -> Error {
        Error::MsgPack(err.to_string())
    }
}
