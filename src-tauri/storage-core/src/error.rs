use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{message}")]
    Refused {
        reason: &'static str,
        message: String,
    },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("database error: {0}")]
    Db(#[source] rusqlite::Error),
    #[error("invalid argument: {0}")]
    InvalidArg(String),
    /// The sync server took nothing because a limit of the plan that pays
    /// for the space was reached. `reason` is the server's word for which
    /// limit, and reaches the UI as it is.
    #[error("{message}")]
    OverLimit { reason: String, message: String },
    /// The sync server refused, and `reason` is its own code for why. The
    /// UI translates the codes it knows.
    #[error("{message}")]
    ServerRefused { reason: String, message: String },
}

impl AppError {
    /// The limit that was reached, when that is what this error is.
    pub fn limit(&self) -> Option<&str> {
        match self {
            Self::OverLimit { reason, .. } => Some(reason),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        crate::note_schema::refusal(&err).unwrap_or(Self::Db(err))
    }
}

pub type AppResult<T> = Result<T, AppError>;
