//! In-process X/Twitter timeline extractor.
//!
//! This is the former standalone `xtractor` worker, brought into the app so no
//! external binary is downloaded or spawned. The upstream "grabber" that
//! uploaded timelines and auth tokens to third-party servers is deliberately
//! omitted: tokens never leave the machine and are only sent to X itself.

mod error;
mod extract;
#[cfg(test)]
mod golden;
mod loose;
mod operations;
mod parse;
pub(crate) mod pool;
mod session;
mod sessions;
mod signer;
mod x;

pub use error::{ErrorKind, ExtractError, Result};

use serde_json::Value;
use session::Session;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How reposts are treated. `Original` is an older saved setting that the
/// extractor treats like `Include`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reposts {
    #[default]
    Skip,
    Include,
    Original,
}
impl Reposts {
    /// Reads the mode as saved in settings, history and the batch queue.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "skip" => Some(Self::Skip),
            "include" => Some(Self::Include),
            "original" => Some(Self::Original),
            _ => None,
        }
    }
}

/// One extraction request. Pages keep every media type and text-only posts;
/// the app applies its own media filters afterwards.
#[derive(Clone, Debug)]
pub struct Request {
    pub url: String,
    pub auth_token: String,
    pub cursor: String,
    pub retweets: Reposts,
    pub count: usize,
}
impl Default for Request {
    fn default() -> Self {
        Self {
            url: String::new(),
            auth_token: String::new(),
            cursor: String::new(),
            retweets: Reposts::Skip,
            count: 100,
        }
    }
}
impl Request {
    pub fn validate(&mut self) -> Result<()> {
        self.auth_token = self.auth_token.trim().to_owned();
        if !self.auth_token.is_empty()
            && (self.auth_token.len() != 40
                || !self.auth_token.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return Err(ExtractError::new(
                ErrorKind::AuthInvalid,
                "auth_token must contain exactly 40 ASCII letters or digits",
            ));
        }
        if self.url.len() > 8192 || self.cursor.len() > 16384 || !(1..=100).contains(&self.count) {
            return Err(ExtractError::invalid("Invalid extraction request limits"));
        }
        let target = extract::classify(&self.url)?;
        if self.auth_token.is_empty()
            && (matches!(target, extract::Target::Likes | extract::Target::Bookmarks)
                || matches!(target, extract::Target::User { ref timeline, .. } if timeline == "likes"))
        {
            return Err(ExtractError::new(
                ErrorKind::AuthInvalid,
                "Private lists require an auth_token from their owner",
            ));
        }
        Ok(())
    }
}

/// How long a session is used before it is rebuilt, as the former worker did.
const SESSION_LIFETIME: Duration = Duration::from_secs(3 * 3600);

/// A reusable extractor. One signed-in X session is kept per auth token, up to
/// [`sessions::CAPACITY`] tokens, and rebuilt after [`SESSION_LIFETIME`].
pub struct Runtime {
    data_dir: PathBuf,
    sessions: sessions::Sessions<Session>,
}
impl Runtime {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            sessions: sessions::Sessions::new(sessions::CAPACITY),
        }
    }
    pub async fn execute(&mut self, mut request: Request) -> Result<Value> {
        request.validate()?;
        let now = Instant::now();
        if self.sessions.get(&request.auth_token, now).is_none() {
            let session = Session::new(&request.auth_token, &self.data_dir).await?;
            self.sessions
                .insert(&request.auth_token, now + SESSION_LIFETIME, session);
        }
        let session = self
            .sessions
            .get(&request.auth_token, now)
            .expect("session initialized");
        match tokio::time::timeout(Duration::from_secs(300), extract::run(session, &request)).await
        {
            Ok(Ok(data)) => Ok(data),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(ExtractError::new(
                ErrorKind::Network,
                "Extraction timed out",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_credentials_are_never_echoed_in_errors() {
        let token = "secret-token\nCookie: stolen";
        let mut request = Request {
            url: "owner".into(),
            auth_token: token.into(),
            ..Request::default()
        };
        let error = request.validate().unwrap_err();
        assert!(!error.to_string().contains(token));
        assert_eq!(error.kind, ErrorKind::AuthInvalid);
    }
}
