use std::fmt;

pub type Result<T> = std::result::Result<T, ExtractError>;

/// What went wrong talking to X. Retry, token and search handling branch on
/// this; the message is for people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// No connection, a dropped connection or a request timeout.
    Network,
    /// X answered with a server error that usually clears on its own.
    ServerTransient,
    RateLimited,
    /// The auth_token is invalid or expired.
    AuthInvalid,
    /// The signed-in X account is locked.
    AccountLocked,
    UserSuspended,
    /// X refused this network (HTTP 403).
    IpBlocked,
    UserNotFound,
    /// Another account's likes were requested; likes are private.
    PrivateSourceMismatch,
    /// The request itself was not valid, so it was never sent.
    InvalidRequest,
    Other,
}

impl ErrorKind {
    /// The stable snake_case name used in logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::ServerTransient => "server_transient",
            Self::RateLimited => "rate_limited",
            Self::AuthInvalid => "auth_invalid",
            Self::AccountLocked => "account_locked",
            Self::UserSuspended => "user_suspended",
            Self::IpBlocked => "ip_blocked",
            Self::UserNotFound => "user_not_found",
            Self::PrivateSourceMismatch => "private_source_mismatch",
            Self::InvalidRequest => "invalid_request",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct ExtractError {
    pub kind: ErrorKind,
    pub message: String,
    pub status_code: Option<u16>,
    pub retry_after_seconds: Option<u64>,
    pub reset_at_unix: Option<i64>,
}

impl ExtractError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            status_code: None,
            retry_after_seconds: None,
            reset_at_unix: None,
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidRequest, message)
    }
    pub fn other(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}
impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}
impl std::error::Error for ExtractError {}
impl From<serde_json::Error> for ExtractError {
    fn from(_: serde_json::Error) -> Self {
        Self::other("Invalid JSON response")
    }
}
impl From<reqwest::Error> for ExtractError {
    fn from(error: reqwest::Error) -> Self {
        Self::new(
            ErrorKind::Network,
            if error.is_timeout() {
                "Request to X timed out"
            } else {
                "Could not connect to X"
            },
        )
    }
}
impl From<std::io::Error> for ExtractError {
    fn from(error: std::io::Error) -> Self {
        Self::other(format!("I/O error: {}", error.kind()))
    }
}
