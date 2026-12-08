use super::{
    error::{ErrorKind, ExtractError, Result},
    operations::{self, Catalog, Operation},
    parse::string,
    signer::Signer,
};
use reqwest::{
    Client, Method,
    cookie::{CookieStore, Jar},
    header::HeaderMap,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use url::Url;

pub const USER_AGENT: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const BEARER: &str = "Bearer AAAAAAAAAAAAAAAAAAAAANRILgAAAAAAnNwIzUejRCOuH5E6I8xnZz4puTs%3D1Zv7ttfk8LF81IUq16cHjhLTvJu4FA33AGWWjCpTnA";
/// How often a session may re-read query IDs from X's web bundle. A 404 can
/// also mean a missing account, so this keeps lookups from refetching it.
const REDISCOVERY_INTERVAL: Duration = Duration::from_secs(30 * 60);
const BODY_LIMIT: usize = 24 * 1024 * 1024;

pub struct Session {
    pub client: Client,
    jar: Arc<Jar>,
    token: String,
    csrf: String,
    signer: Option<Signer>,
    api_root: String,
    site_root: Url,
    /// Where X's web bundles are served from.
    assets_root: String,
    /// Where discovered query IDs are saved; none in tests.
    data_dir: Option<PathBuf>,
    lookups: HashMap<String, (Instant, Value)>,
    owner: Option<(Instant, Value)>,
    operations: Catalog,
    last_discovery: Option<Instant>,
    pub rate_limit: Option<Value>,
    reset_at: Option<i64>,
}

pub async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(ExtractError::other("X response exceeds size limit"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > limit {
            return Err(ExtractError::other("X response exceeds size limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
pub async fn discovery(client: &Client, address: &str, limit: usize) -> Result<String> {
    let response = client.get(address).header("Accept", "*/*").send().await?;
    if !response.status().is_success() {
        return Err(ExtractError::new(
            ErrorKind::Network,
            format!("X discovery returned HTTP {}", response.status().as_u16()),
        ));
    }
    String::from_utf8(bounded_body(response, limit).await?)
        .map_err(|_| ExtractError::other("X discovery returned invalid UTF-8"))
}

impl Session {
    pub async fn new(token: &str, data_dir: &Path) -> Result<Self> {
        let mut session = Self::with_roots(token, "https://x.com/", "https://x.com/i/api")?;
        session.signer = Signer::load_or_fetch(&session.client, data_dir).await;
        session.operations = operations::load(data_dir);
        session.data_dir = Some(data_dir.to_path_buf());
        Ok(session)
    }
    fn with_roots(token: &str, site_root: &str, api_root: &str) -> Result<Self> {
        let site_root =
            Url::parse(site_root).map_err(|_| ExtractError::invalid("Invalid site root"))?;
        let jar = Arc::new(Jar::default());
        let csrf: String = (0..16)
            .map(|_| format!("{:02x}", rand::random::<u8>()))
            .collect();
        jar.add_cookie_str(&format!("ct0={csrf}; Path=/"), &site_root);
        if !token.is_empty() {
            jar.add_cookie_str(&format!("auth_token={token}; Path=/"), &site_root);
        }
        // The app's configured proxy (if any) applies to every X request.
        let client = crate::network::proxy::builder()
            .user_agent(USER_AGENT)
            .cookie_provider(jar.clone())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()?;
        Ok(Self {
            client,
            jar,
            token: token.into(),
            csrf,
            signer: None,
            api_root: api_root.into(),
            site_root,
            assets_root: "https://abs.twimg.com".into(),
            data_dir: None,
            lookups: HashMap::new(),
            owner: None,
            operations: Catalog::default(),
            last_discovery: None,
            rate_limit: None,
            reset_at: None,
        })
    }
    fn cookie(&self, name: &str) -> Option<String> {
        let header = self.jar.cookies(&self.site_root)?;
        header.to_str().ok()?.split(';').find_map(|part| {
            part.trim()
                .split_once('=')
                .filter(|(key, _)| *key == name)
                .map(|(_, value)| value.into())
        })
    }
    fn update_rate_limit(&mut self, headers: &HeaderMap) {
        let number = |key: &str| {
            headers
                .get(key)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<i64>().ok())
        };
        let (limit, remaining, reset) = (
            number("x-rate-limit-limit"),
            number("x-rate-limit-remaining"),
            number("x-rate-limit-reset"),
        );
        if limit.is_none() && remaining.is_none() && reset.is_none() {
            return;
        }
        self.reset_at = reset;
        let mut rate = json!({"limit":limit.unwrap_or(-1),"remaining":remaining.unwrap_or(-1)});
        if let Some(reset) = reset.and_then(|v| chrono::DateTime::from_timestamp(v, 0)) {
            rate["reset_at"] = reset
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                .into();
        }
        self.rate_limit = Some(rate);
    }
    async fn request_once(
        &mut self,
        endpoint: &str,
        variables: &Value,
        features: &Value,
        toggles: &Value,
    ) -> Result<Value> {
        let is_search = endpoint.ends_with("/SearchTimeline");
        let method = if is_search { Method::POST } else { Method::GET };
        let address = format!("{}{endpoint}", self.api_root);
        let mut request = self
            .client
            .request(method.clone(), address)
            .header("Accept", "*/*")
            .header("Accept-Language", "en-US,en;q=0.5")
            .header("Content-Type", "application/json")
            .header("Referer", self.site_root.as_str())
            .header("Authorization", BEARER)
            .header("X-Twitter-Client-Language", "en")
            .header("X-Twitter-Active-User", "yes")
            .header(
                "X-Csrf-Token",
                self.cookie("ct0").unwrap_or_else(|| self.csrf.clone()),
            )
            .header("Sec-Fetch-Dest", "empty")
            .header("Sec-Fetch-Mode", "cors")
            .header("Sec-Fetch-Site", "same-origin");
        if !self.token.is_empty() {
            request = request.header("X-Twitter-Auth-Type", "OAuth2Session");
        }
        if let Some(signer) = &self.signer {
            request = request.header(
                "X-Client-Transaction-Id",
                signer.generate(method.as_str(), endpoint),
            );
        }
        if is_search {
            request = request.json(&json!({"queryId":endpoint.split('/').nth(2).unwrap_or_default(),"variables":variables,"features":features,"fieldToggles":toggles}));
        } else {
            request = request.query(&[
                ("variables", variables.to_string()),
                ("features", features.to_string()),
                ("fieldToggles", toggles.to_string()),
            ]);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        self.update_rate_limit(&headers);
        let bytes = bounded_body(response, BODY_LIMIT).await?;
        let body = serde_json::from_slice::<Value>(&bytes).ok();
        let classified = body.as_ref().and_then(classify_errors);
        if status >= 400 || classified.is_some() {
            let (kind, message) = classified.unwrap_or_else(|| {
                (
                    match status {
                        429 => ErrorKind::RateLimited,
                        401 => ErrorKind::AuthInvalid,
                        403 => ErrorKind::IpBlocked,
                        404 => ErrorKind::UserNotFound,
                        500 | 502 | 503 | 504 | 522 | 530 => ErrorKind::ServerTransient,
                        _ => ErrorKind::Other,
                    },
                    format!("X returned HTTP {status}"),
                )
            });
            let mut error = ExtractError::new(kind, message);
            error.status_code = Some(status);
            error.reset_at_unix = self.reset_at;
            let retry = headers
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| {
                    v.parse::<u64>().ok().or_else(|| {
                        chrono::DateTime::parse_from_rfc2822(v)
                            .ok()
                            .map(|d| (d.timestamp() - chrono::Utc::now().timestamp()).max(0) as u64)
                    })
                })
                .or_else(|| {
                    self.reset_at
                        .map(|reset| (reset - chrono::Utc::now().timestamp()).max(0) as u64)
                });
            error.retry_after_seconds = retry.filter(|v| *v > 0);
            return Err(error);
        }
        body.ok_or_else(|| ExtractError::other("X returned invalid JSON"))
    }
    async fn request(
        &mut self,
        endpoint: &str,
        variables: Value,
        features: Value,
        toggles: Value,
    ) -> Result<Value> {
        let result = tokio::time::timeout(Duration::from_secs(20), async {
            let first = self
                .request_once(endpoint, &variables, &features, &toggles)
                .await;
            if first
                .as_ref()
                .is_err_and(|e| e.kind == ErrorKind::ServerTransient)
            {
                tokio::time::sleep(Duration::from_millis(500)).await;
                self.request_once(endpoint, &variables, &features, &toggles)
                    .await
            } else {
                first
            }
        })
        .await;
        result.unwrap_or_else(|_| Err(ExtractError::new(ErrorKind::Network, "X request timed out")))
    }
    pub async fn lookup(&mut self, handle: &str) -> Result<Value> {
        let key = handle.trim_start_matches('@').to_ascii_lowercase();
        if let Some((expiry, body)) = self.lookups.get(&key)
            && Instant::now() < *expiry
        {
            return Ok(body.clone());
        }
        let body = self
            .call(
                Operation::UserByScreenName,
                json!({"screen_name":key,"withGrokTranslatedBio":false}),
                profile_features(),
                json!({"withAuxiliaryUserLabels":true}),
            )
            .await?;
        if !string(&body["data"]["user"]["result"]["rest_id"]).is_empty() {
            if self.lookups.len() >= 128 {
                self.lookups.clear();
            }
            self.lookups.insert(
                key,
                (Instant::now() + Duration::from_secs(300), body.clone()),
            );
        }
        Ok(body)
    }
    pub async fn authenticated_user(&mut self) -> Result<Value> {
        if self.token.is_empty() {
            return Err(ExtractError::new(
                ErrorKind::AuthInvalid,
                "Private lists require an auth_token from their owner",
            ));
        }
        if let Some((expiry, body)) = &self.owner
            && Instant::now() < *expiry
        {
            return Ok(body.clone());
        }
        discovery(
            &self.client,
            self.site_root.join("home").unwrap().as_str(),
            2 * 1024 * 1024,
        )
        .await?;
        let cookie = self.cookie("twid").unwrap_or_default();
        let decoded: String = url::form_urlencoded::parse(format!("value={cookie}").as_bytes())
            .next()
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        let id = decoded
            .strip_prefix("u=")
            .filter(|id| !id.is_empty() && id.len() <= 25 && id.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| {
                ExtractError::new(
                    ErrorKind::AuthInvalid,
                    "Could not identify the signed-in account. Re-enter a valid auth_token",
                )
            })?;
        let body = self
            .call(
                Operation::UserByRestId,
                json!({"userId":id}),
                profile_features(),
                json!({}),
            )
            .await?;
        if string(&body["data"]["user"]["result"]["rest_id"]) != id {
            return Err(ExtractError::other(
                "Could not resolve the signed-in account's user ID",
            ));
        }
        self.owner = Some((Instant::now() + Duration::from_secs(300), body.clone()));
        Ok(body)
    }
    pub async fn timeline(
        &mut self,
        operation: Operation,
        id: &str,
        count: usize,
        cursor: &str,
    ) -> Result<Value> {
        let mut variables = json!({"count":count,"includePromotedContent":false});
        if operation != Operation::Bookmarks {
            variables["userId"] = id.into();
            variables["withVoice"] = true.into();
            if operation == Operation::UserTweetsAndReplies {
                variables["withCommunity"] = true.into();
            } else {
                variables["withQuickPromoteEligibilityTweetFields"] = false.into();
            }
            if matches!(operation, Operation::UserMedia | Operation::Likes) {
                variables["withClientEventToken"] = false.into();
                variables["withBirdwatchNotes"] = false.into();
            }
        }
        if !cursor.is_empty() {
            variables["cursor"] = cursor.into();
        }
        self.call(
            operation,
            variables,
            timeline_features(),
            json!({"withArticlePlainText":false}),
        )
        .await
    }
    pub async fn search(
        &mut self,
        query: &str,
        product: &str,
        count: usize,
        cursor: &str,
    ) -> Result<Value> {
        let mut variables = json!({"rawQuery":query,"count":count,"querySource":"typed_query","product":product,"withGrokTranslatedBio":false,"includePromotedContent":false});
        if !cursor.is_empty() {
            variables["cursor"] = cursor.into();
        }
        self.call(
            Operation::SearchTimeline,
            variables,
            timeline_features(),
            json!({"withArticlePlainText":false}),
        )
        .await
        .map_err(search_error)
    }
    /// Sends `operation`. A 404 means its query ID may be out of date: the
    /// current IDs are then read from X's web bundle, and if this operation's
    /// ID changed the request is sent once more.
    async fn call(
        &mut self,
        operation: Operation,
        variables: Value,
        features: Value,
        toggles: Value,
    ) -> Result<Value> {
        let used = self.operations.id(operation).to_owned();
        let result = self
            .send(
                operation,
                variables.clone(),
                features.clone(),
                toggles.clone(),
            )
            .await;
        if result
            .as_ref()
            .is_err_and(|error| error.status_code == Some(404))
            && self.rediscover().await
            && self.operations.id(operation) != used
        {
            return self.send(operation, variables, features, toggles).await;
        }
        result
    }
    async fn send(
        &mut self,
        operation: Operation,
        variables: Value,
        mut features: Value,
        mut toggles: Value,
    ) -> Result<Value> {
        self.operations
            .complete(operation, &mut features, &mut toggles);
        let path = self.operations.path(operation);
        self.request(&path, variables, features, toggles).await
    }
    /// Reads the current query IDs from X's web bundle and saves them. Runs at
    /// most once per [`REDISCOVERY_INTERVAL`]; returns whether IDs were found.
    async fn rediscover(&mut self) -> bool {
        if self
            .last_discovery
            .is_some_and(|at| at.elapsed() < REDISCOVERY_INTERVAL)
        {
            return false;
        }
        self.last_discovery = Some(Instant::now());
        let found = match self.read_bundle().await {
            Ok(found) if !found.is_empty() => found,
            Ok(_) => {
                crate::platform::logging::warn(
                    "X's web bundle lists none of the operations the app uses.",
                );
                return false;
            }
            Err(error) => {
                crate::platform::logging::warn(format!(
                    "Could not read X's current query IDs: {}",
                    error.message
                ));
                return false;
            }
        };
        self.operations.merge(found);
        if let Some(directory) = &self.data_dir {
            operations::save(directory, &self.operations);
        }
        crate::platform::logging::info("Updated X query IDs from its web bundle.");
        true
    }
    async fn read_bundle(&self) -> Result<Catalog> {
        let page = discovery(&self.client, self.site_root.as_str(), 2 * 1024 * 1024).await?;
        let pattern = regex::Regex::new(&format!(
            r"{}/responsive-web/client-web/main\.[A-Za-z0-9_-]+\.js",
            regex::escape(&self.assets_root)
        ))
        .unwrap();
        let bundle = pattern
            .find(&page)
            .ok_or_else(|| ExtractError::other("Official main bundle was not found"))?;
        Ok(operations::parse(
            &discovery(&self.client, bundle.as_str(), 10 * 1024 * 1024).await?,
        ))
    }
}
fn search_error(mut error: ExtractError) -> ExtractError {
    if error.status_code == Some(404) {
        error.kind = ErrorKind::Other;
        error.message = "Search endpoint is unavailable; X may have changed its search API".into();
        error.retry_after_seconds = None;
        error.reset_at_unix = None;
    }
    error
}
pub(super) fn classify_errors(body: &Value) -> Option<(ErrorKind, String)> {
    let errors = body["errors"].as_array().filter(|v| !v.is_empty())?;
    for error in errors {
        let message = string(&error["message"]);
        let lower = message.to_ascii_lowercase();
        let code = error["code"].as_u64().unwrap_or_default();
        let kind = if lower.contains("could not authenticate") || [32, 89, 215].contains(&code) {
            ErrorKind::AuthInvalid
        } else if lower.contains("account is temporarily locked")
            || lower.contains("account has been locked")
            || code == 326
        {
            ErrorKind::AccountLocked
        } else if lower.contains("has been suspended") || code == 63 {
            ErrorKind::UserSuspended
        } else if lower.contains("rate limit") || code == 88 {
            ErrorKind::RateLimited
        } else if lower.starts_with("timeout") || error["source"] == "Server" {
            ErrorKind::ServerTransient
        } else {
            continue;
        };
        return Some((kind, message.chars().take(400).collect()));
    }
    Some((
        ErrorKind::Other,
        string(&errors[0]["message"]).chars().take(400).collect(),
    ))
}
fn profile_features() -> Value {
    json!({"hidden_profile_subscriptions_enabled":true,"payments_enabled":false,"rweb_xchat_enabled":false,
        "profile_label_improvements_pcf_label_in_post_enabled":true,"rweb_tipjar_consumption_enabled":true,"verified_phone_label_enabled":false,
        "highlights_tweets_tab_ui_enabled":true,"responsive_web_twitter_article_notes_tab_enabled":true,"subscriptions_feature_can_gift_premium":true,
        "creator_subscriptions_tweet_preview_api_enabled":true,"responsive_web_graphql_skip_user_profile_image_extensions_enabled":false,
        "responsive_web_graphql_timeline_navigation_enabled":true,"subscriptions_verification_info_is_identity_verified_enabled":true,
        "subscriptions_verification_info_verified_since_enabled":true})
}
fn timeline_features() -> Value {
    serde_json::from_str(include_str!("timeline_features.json"))
        .expect("embedded feature flags are valid JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A fake x.com: the built-in query IDs are stale (404), and the web
    /// bundle lists a new ID for UserTweets only.
    async fn fake_x() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, page_root) = (seen.clone(), root.clone());
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = socket.read(&mut buffer).await.unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let line = String::from_utf8_lossy(&request).into_owned();
                let path = line.split_whitespace().nth(1).unwrap_or_default();
                let path = path.split('?').next().unwrap().to_owned();
                log.lock().unwrap().push(path.clone());
                let (status, body) = match path.as_str() {
                    "/" => (
                        "200 OK",
                        format!(
                            r#"<script src="{page_root}/responsive-web/client-web/main.test1.js"></script>"#
                        ),
                    ),
                    "/responsive-web/client-web/main.test1.js" => (
                        "200 OK",
                        r#"e.exports={queryId:"NewTweets_1234567",operationName:"UserTweets",metadata:{featureSwitches:[],fieldToggles:[]}}}"#.into(),
                    ),
                    "/i/api/graphql/NewTweets_1234567/UserTweets" => {
                        ("200 OK", r#"{"data":{"fresh":true}}"#.into())
                    }
                    _ => ("404 Not Found", String::new()),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        (root, seen)
    }

    fn session(root: &str, data_dir: &Path) -> Session {
        let mut session =
            Session::with_roots("", &format!("{root}/"), &format!("{root}/i/api")).unwrap();
        session.assets_root = root.into();
        session.data_dir = Some(data_dir.to_path_buf());
        session
    }

    #[tokio::test]
    async fn a_stale_query_id_is_rediscovered_retried_and_saved() {
        let (root, seen) = fake_x().await;
        let directory = crate::download::saved_files::tests::Fixture::new();
        let mut session = session(&root, &directory.0);
        let body = session
            .timeline(Operation::UserTweets, "1", 20, "")
            .await
            .unwrap();
        assert_eq!(body["data"]["fresh"], true);
        assert_eq!(
            *seen.lock().unwrap(),
            [
                "/i/api/graphql/E8Wq-_jFSaU7hxVcuOPR9g/UserTweets",
                "/",
                "/responsive-web/client-web/main.test1.js",
                "/i/api/graphql/NewTweets_1234567/UserTweets",
            ]
        );
        // The next session starts with the ID that worked.
        assert_eq!(
            operations::load(&directory.0).id(Operation::UserTweets),
            "NewTweets_1234567"
        );
        seen.lock().unwrap().clear();
        let mut next = self::session(&root, &directory.0);
        next.operations = operations::load(&directory.0);
        next.timeline(Operation::UserTweets, "1", 20, "")
            .await
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            ["/i/api/graphql/NewTweets_1234567/UserTweets"]
        );
    }

    #[tokio::test]
    async fn a_missing_account_does_not_refetch_the_bundle_on_every_lookup() {
        let (root, seen) = fake_x().await;
        let directory = crate::download::saved_files::tests::Fixture::new();
        let mut session = session(&root, &directory.0);
        for _ in 0..3 {
            let error = session.lookup("nobody").await.unwrap_err();
            assert_eq!(error.kind, ErrorKind::UserNotFound);
        }
        let seen = seen.lock().unwrap();
        let bundle_reads = seen.iter().filter(|path| path.ends_with(".js")).count();
        assert_eq!(bundle_reads, 1, "{seen:?}");
        // The bundle had no new UserByScreenName ID, so nothing was retried.
        assert_eq!(seen.len(), 3 + 2, "{seen:?}");
    }
}
