//! The app's shared extractor.
//!
//! One [`Runtime`] is reused across requests and rebuilt when the configured
//! proxy changes. It keeps a session per auth_token, so token rotation does
//! not rebuild sessions.
//!
//! Requests wait their turn for it, so pages are fetched one at a time across
//! the whole app, whichever token they use. This is deliberate: X limits
//! requests per account and per network, and parallel fetches from one IP
//! risk the IP being blocked for every token. Pacing between pages is set in
//! `fetch::pacing`.
use crate::download::engine::ExtractionOptions;
use crate::extractor::{self, Runtime};
use crate::fetch::error::FetchError;
use crate::fetch::strategy::Request;
use serde_json::Value;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::Mutex;

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Pool {
    runtime: Option<Runtime>,
    proxy: u64,
}
fn pool() -> &'static Mutex<Pool> {
    static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();
    POOL.get_or_init(Default::default)
}
async fn cancelled(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) && !SHUTDOWN.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn build_request(options: &ExtractionOptions, route: &Request, count: usize) -> extractor::Request {
    extractor::Request {
        url: route.source.clone(),
        auth_token: options.auth_token.clone(),
        cursor: route.cursor.clone(),
        retweets: route.retweets,
        count: count.clamp(1, 100),
    }
}

pub async fn request(
    options: &ExtractionOptions,
    route: &Request,
    count: usize,
    cancel: Arc<AtomicBool>,
) -> Result<Value, FetchError> {
    let data_dir = crate::download::engine::app_data_dir()
        .ok_or("Could not locate the application data folder.")?;
    let generation = crate::network::proxy::generation();
    let mut pool = tokio::select! {
        guard = pool().lock() => guard,
        _ = cancelled(&cancel) => return Err(FetchError::Cancelled),
    };
    // A changed proxy needs a fresh session built through the new route.
    if pool.runtime.is_some() && pool.proxy != generation {
        pool.runtime = None;
    }
    if pool.runtime.is_none() {
        pool.runtime = Some(Runtime::new(data_dir));
        pool.proxy = generation;
    }
    let runtime = pool.runtime.as_mut().expect("runtime was just created");
    let extraction = build_request(options, route, count);
    let timeout = crate::network::timeouts::fetch();
    let result = tokio::select! {
        result = tokio::time::timeout(timeout, runtime.execute(extraction)) => match result {
            Ok(result) => result,
            Err(_) => return Err(FetchError::TimedOut { seconds: timeout.as_secs() }),
        },
        _ = cancelled(&cancel) => return Err(FetchError::Cancelled),
    };
    match result {
        Ok(data) if data.is_object() => Ok(data),
        Ok(_) => Err("X returned a page without data.".into()),
        Err(error) => Err(FetchError::X(error)),
    }
}

pub async fn shutdown() {
    SHUTDOWN.store(true, Ordering::Relaxed);
    pool().lock().await.runtime = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::Reposts;

    #[test]
    fn requests_carry_the_route_and_a_clamped_page_size() {
        let options = ExtractionOptions {
            auth_token: "a".repeat(40),
            retweets: "ignored".into(),
            ..Default::default()
        };
        let route = Request {
            source: "https://x.com/demo".into(),
            cursor: "next".into(),
            retweets: Reposts::Include,
            combined: false,
            reposts: false,
        };
        let request = build_request(&options, &route, 250);
        assert_eq!(request.url, "https://x.com/demo");
        assert_eq!(request.auth_token, "a".repeat(40));
        assert_eq!(request.cursor, "next");
        assert_eq!(request.retweets, Reposts::Include);
        assert_eq!(
            request.count, 100,
            "page size is clamped to the API maximum"
        );
    }

    #[tokio::test]
    async fn shutdown_clears_the_shared_runtime() {
        pool().lock().await.runtime = Some(Runtime::new(std::path::PathBuf::from(".")));
        shutdown().await;
        assert!(pool().lock().await.runtime.is_none());
        SHUTDOWN.store(false, Ordering::Relaxed);
    }
}
