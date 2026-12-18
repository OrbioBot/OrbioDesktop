use thiserror::Error;

/// Errors produced while reading a platform response or building a sync
/// snapshot. Network errors belong in the client layer, not here.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PlatformError {
    #[error("platform returned an unsuccessful response")]
    Unsuccessful,

    #[error("missing field: {0}")]
    Missing(&'static str),

    #[error("could not parse {context}: {message}")]
    Parse {
        context: &'static str,
        message: String,
    },

    #[error("this account is not a creator account")]
    NotCreator,

    #[error("the platform session is invalid or expired")]
    InvalidSession,

    #[error("the platform rate limited the request")]
    RateLimited,

    #[error("invalid endpoint path")]
    InvalidPath,

    #[error("network error: {0}")]
    Network(String),

    #[error("platform returned HTTP {status}")]
    Http { status: u16, body: String },

    #[error("the claim link or token is not valid")]
    InvalidClaim,
}

impl PlatformError {
    pub fn parse(context: &'static str, error: impl std::fmt::Display) -> Self {
        Self::Parse {
            context,
            message: error.to_string(),
        }
    }
}
