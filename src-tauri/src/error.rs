use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("rete: {0}")]
    Http(#[from] reqwest::Error),
    /// The status is kept because a 401 means "token no longer valid" and
    /// the poller stops the whole run on it instead of failing every PR.
    #[error("Asana ({status}): {message}")]
    Asana { status: u16, message: String },
    #[error("GitHub ({status}): {message}")]
    GitHub { status: u16, message: String },
    #[error("token {0} non configurato")]
    NoToken(&'static str),
    #[error("{0}")]
    Msg(String),
}

impl AppError {
    pub fn msg(s: impl Into<String>) -> Self {
        AppError::Msg(s.into())
    }

    /// Errors that will hit every following request the same way: no point
    /// in trying the next PR of the run.
    pub fn is_fatal_for_run(&self) -> bool {
        match self {
            AppError::GitHub { status, message } => {
                *status == 401 || (*status == 403 || *status == 429) && message.contains("limite")
            }
            AppError::Asana { status, .. } => *status == 401,
            AppError::NoToken(_) => true,
            _ => false,
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

pub type AppResult<T> = Result<T, AppError>;
