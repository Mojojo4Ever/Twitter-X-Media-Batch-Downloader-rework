//! The X sessions kept between requests, one per auth_token.
//!
//! Token rotation switches between a few tokens. Keeping each token's session
//! keeps its cookies, account lookups and signed-in account across turns,
//! instead of rebuilding the session whenever the token changes.
use std::time::Instant;

/// Sessions are dropped least recently used first once this many are kept.
pub(super) const CAPACITY: usize = 4;

pub(super) struct Sessions<T> {
    /// Least recently used first.
    kept: Vec<(String, Instant, T)>,
    capacity: usize,
}

impl<T> Sessions<T> {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            kept: Vec::new(),
            capacity: capacity.max(1),
        }
    }

    /// The session for `token`, if one is kept and has not expired. It
    /// becomes the most recently used.
    pub(super) fn get(&mut self, token: &str, now: Instant) -> Option<&mut T> {
        self.kept.retain(|(_, expires, _)| now < *expires);
        let index = self.kept.iter().position(|(kept, ..)| kept == token)?;
        let session = self.kept.remove(index);
        self.kept.push(session);
        self.kept.last_mut().map(|(.., session)| session)
    }

    /// Keeps `session` for `token` until `expires`, dropping the least
    /// recently used session when full.
    pub(super) fn insert(&mut self, token: &str, expires: Instant, session: T) -> &mut T {
        self.kept.retain(|(kept, ..)| kept != token);
        if self.kept.len() >= self.capacity {
            self.kept.remove(0);
        }
        self.kept.push((token.into(), expires, session));
        self.kept.last_mut().map(|(.., session)| session).unwrap()
    }

    #[cfg(test)]
    fn tokens(&self) -> Vec<&str> {
        self.kept.iter().map(|(token, ..)| token.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rotating_tokens_reuse_their_sessions() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut sessions = Sessions::new(4);
        sessions.insert("a", later, 1);
        sessions.insert("b", later, 2);
        assert_eq!(sessions.get("a", now), Some(&mut 1));
        assert_eq!(sessions.get("b", now), Some(&mut 2));
        *sessions.get("a", now).unwrap() += 10;
        assert_eq!(
            sessions.get("a", now),
            Some(&mut 11),
            "the same session is kept"
        );
        assert_eq!(sessions.get("c", now), None);
    }

    #[test]
    fn the_least_recently_used_session_is_dropped_when_full() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut sessions = Sessions::new(2);
        sessions.insert("a", later, 1);
        sessions.insert("b", later, 2);
        sessions.get("a", now);
        sessions.insert("c", later, 3);
        assert_eq!(sessions.tokens(), ["a", "c"]);
        assert_eq!(sessions.get("b", now), None);
    }

    #[test]
    fn expired_sessions_are_rebuilt() {
        let now = Instant::now();
        let mut sessions = Sessions::new(4);
        sessions.insert("a", now + Duration::from_secs(1), 1);
        sessions.insert("b", now + Duration::from_secs(60), 2);
        assert_eq!(sessions.get("a", now + Duration::from_secs(2)), None);
        assert_eq!(sessions.tokens(), ["b"]);
    }

    #[test]
    fn replacing_a_token_keeps_one_session_for_it() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let mut sessions = Sessions::new(2);
        sessions.insert("a", later, 1);
        sessions.insert("b", later, 2);
        sessions.insert("a", later, 3);
        assert_eq!(sessions.tokens(), ["b", "a"]);
        assert_eq!(sessions.get("a", now), Some(&mut 3));
    }
}
