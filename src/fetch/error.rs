//! Why fetching a timeline page failed.
//!
//! Retry, token rotation, token checks and account search branch on the
//! variant and the extractor's [`ErrorKind`]. Callers that report to people
//! use `to_string()`, which never shows internal encodings.
use crate::extractor::{ErrorKind, ExtractError};
use std::fmt;

/// The text shown for a cancelled fetch. Code that only has the message
/// compares against it, so keep it in step with [`FetchError::Cancelled`].
pub const CANCELLED: &str = "Extraction cancelled.";

#[derive(Debug, Clone)]
pub enum FetchError {
    /// X, or the connection to it, failed.
    X(ExtractError),
    Cancelled,
    /// The whole page took longer than the fetch timeout.
    TimedOut {
        seconds: u64,
    },
    /// A problem on this machine, such as an invalid source or cursor.
    Local(String),
}

impl FetchError {
    /// The extractor's error kind, when X or the network failed.
    pub fn kind(&self) -> Option<ErrorKind> {
        match self {
            Self::X(error) => Some(error.kind),
            _ => None,
        }
    }
}

impl From<ExtractError> for FetchError {
    fn from(error: ExtractError) -> Self {
        Self::X(error)
    }
}

impl From<String> for FetchError {
    fn from(message: String) -> Self {
        Self::Local(message)
    }
}

impl From<&str> for FetchError {
    fn from(message: &str) -> Self {
        Self::Local(message.into())
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::X(error) => match error.kind {
                ErrorKind::RateLimited => match error.retry_after_seconds {
                    Some(seconds) if seconds > 0 => {
                        write!(
                            f,
                            "X rate limited this auth_token. Try again in {seconds}s."
                        )
                    }
                    _ => f.write_str("X rate limited this auth_token. Try again later."),
                },
                ErrorKind::IpBlocked => f.write_str(
                    "X refused requests from this network. Try another connection or proxy.",
                ),
                _ => f.write_str(&error.message),
            },
            Self::Cancelled => f.write_str(CANCELLED),
            Self::TimedOut { seconds } => {
                write!(f, "Fetching from X timed out after {seconds} seconds.")
            }
            Self::Local(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for FetchError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_for_people_carry_no_internal_encoding() {
        let error = FetchError::X(ExtractError::new(
            ErrorKind::UserNotFound,
            "Account is unavailable",
        ));
        assert_eq!(error.to_string(), "Account is unavailable");
        assert_eq!(error.kind(), Some(ErrorKind::UserNotFound));

        let mut limited = ExtractError::new(ErrorKind::RateLimited, "X returned HTTP 429");
        limited.retry_after_seconds = Some(30);
        assert_eq!(
            FetchError::X(limited).to_string(),
            "X rate limited this auth_token. Try again in 30s."
        );

        assert_eq!(FetchError::Cancelled.to_string(), CANCELLED);
        assert_eq!(
            FetchError::from("Invalid combined fetch cursor.").kind(),
            None
        );
    }
}
