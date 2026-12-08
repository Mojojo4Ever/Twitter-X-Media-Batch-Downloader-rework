use super::{
    Reposts, Request,
    error::{ErrorKind, ExtractError, Result},
    operations::Operation,
    parse,
    session::Session,
};
use serde_json::{Value, json};
use url::Url;

#[derive(Debug, PartialEq)]
pub enum Target {
    User { handle: String, timeline: String },
    Likes,
    Bookmarks,
    Search { query: String, product: String },
}
pub fn classify(input: &str) -> Result<Target> {
    let input = input.trim();
    let normalized = if !input.contains('/') {
        format!("https://x.com/{}", input.trim_start_matches('@'))
    } else if !input.contains("://") {
        format!("https://{input}")
    } else {
        input.into()
    };
    let url = Url::parse(&normalized)
        .map_err(|_| ExtractError::invalid("Use an X/Twitter URL or account handle"))?;
    if !["http", "https"].contains(&url.scheme())
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !matches!(
            url.host_str(),
            Some("x.com" | "www.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com")
        )
    {
        return Err(ExtractError::invalid(
            "Use an X/Twitter URL or account handle",
        ));
    }
    let path = url.path().trim_matches('/');
    if path == "i/likes" {
        return Ok(Target::Likes);
    }
    if path == "i/bookmarks" {
        return Ok(Target::Bookmarks);
    }
    if path == "search" {
        let query = url
            .query_pairs()
            .find(|(key, _)| key == "q")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        if query.trim().is_empty() || query.len() > 4096 || query.chars().any(char::is_control) {
            return Err(ExtractError::invalid("Search requires a valid q parameter"));
        }
        let people = url
            .query_pairs()
            .any(|(key, value)| key == "f" && value == "user");
        if people && query.chars().count() > 200 {
            return Err(ExtractError::invalid(
                "Account search requires 1-200 characters",
            ));
        }
        let product = if people {
            "People"
        } else if ["filter:images", "filter:media", "filter:videos"]
            .iter()
            .any(|term| query.contains(term))
        {
            "Media"
        } else {
            "Latest"
        };
        return Ok(Target::Search {
            query,
            product: product.into(),
        });
    }
    let parts: Vec<_> = path.split('/').collect();
    let handle = parts
        .first()
        .copied()
        .unwrap_or_default()
        .trim_start_matches('@');
    if handle.is_empty()
        || handle.len() > 15
        || !handle
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || [
            "i",
            "home",
            "search",
            "explore",
            "settings",
            "messages",
            "notifications",
        ]
        .contains(&handle.to_ascii_lowercase().as_str())
        || parts.len() > 2
    {
        return Err(ExtractError::invalid(
            "Use a profile, media, replies, Likes, Bookmarks, or search URL",
        ));
    }
    let timeline = match parts.get(1).copied().unwrap_or_default() {
        "" | "tweets" | "timeline" => "tweets",
        "media" => "media",
        "with_replies" => "with_replies",
        "likes" => "likes",
        _ => return Err(ExtractError::invalid("Unsupported timeline URL")),
    };
    Ok(Target::User {
        handle: handle.into(),
        timeline: timeline.into(),
    })
}
pub async fn run(session: &mut Session, request: &Request) -> Result<Value> {
    let target = classify(&request.url)?;
    let (account, endpoint) = match &target {
        Target::Likes | Target::Bookmarks => {
            let body = session.authenticated_user().await?;
            (
                parse::profile(&body)?,
                if target == Target::Likes {
                    Operation::Likes
                } else {
                    Operation::Bookmarks
                },
            )
        }
        Target::User { handle, timeline } => {
            let body = if timeline == "likes" {
                session.authenticated_user().await?
            } else {
                session.lookup(handle).await?
            };
            let account = parse::profile(&body)?;
            if timeline == "likes" && !handle.eq_ignore_ascii_case(&account.username) {
                return Err(ExtractError::new(
                    ErrorKind::PrivateSourceMismatch,
                    "Likes are private. Use https://x.com/i/likes or the signed-in account's username",
                ));
            }
            (
                account,
                match timeline.as_str() {
                    "media" => Operation::UserMedia,
                    "with_replies" => Operation::UserTweetsAndReplies,
                    "likes" => Operation::Likes,
                    _ => Operation::UserTweets,
                },
            )
        }
        Target::Search { query, product } => {
            let body = session
                .search(
                    query,
                    product,
                    if product == "People" {
                        request.count.min(40)
                    } else {
                        request.count
                    },
                    &request.cursor,
                )
                .await?;
            if product == "People" {
                let (accounts, cursor) = parse::search_accounts(&body)?;
                return Ok(with_rate_limit(
                    json!({"accounts":accounts,"has_more":!cursor.is_empty(),"next_cursor":cursor}),
                    session,
                ));
            }
            let (tweets, cursor, has_more) = parse::timeline(&body)?;
            return Ok(with_rate_limit(
                json!({"account":{},"tweets":filter(tweets,request),"next_cursor":cursor,"has_more":has_more}),
                session,
            ));
        }
    };
    let body = session
        .timeline(endpoint, &account.id, request.count, &request.cursor)
        .await?;
    let (tweets, cursor, has_more) = parse::timeline(&body)?;
    Ok(with_rate_limit(
        json!({"account":account,"tweets":filter(tweets,request),"next_cursor":cursor,"has_more":has_more}),
        session,
    ))
}
fn with_rate_limit(mut response: Value, session: &Session) -> Value {
    if let Some(rate) = &session.rate_limit {
        response["rate_limit"] = rate.clone();
    }
    response
}
fn filter(mut tweets: Vec<parse::Tweet>, request: &Request) -> Vec<parse::Tweet> {
    if request.retweets == Reposts::Skip {
        tweets.retain(|tweet| !tweet.is_repost);
    }
    tweets
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_sources_and_search_routes_are_recognized() {
        assert_eq!(
            classify("@Owner").unwrap(),
            Target::User {
                handle: "Owner".into(),
                timeline: "tweets".into()
            }
        );
        assert_eq!(
            classify("twitter.com/owner/media").unwrap(),
            Target::User {
                handle: "owner".into(),
                timeline: "media".into()
            }
        );
        assert_eq!(classify("https://x.com/i/likes").unwrap(), Target::Likes);
        assert_eq!(
            classify("https://x.com/i/bookmarks").unwrap(),
            Target::Bookmarks
        );
        assert_eq!(
            classify("https://x.com/search?q=from%3Aowner+filter%3Amedia&f=live").unwrap(),
            Target::Search {
                query: "from:owner filter:media".into(),
                product: "Media".into()
            }
        );
        assert!(classify("https://example.com/owner").is_err());
        assert!(classify("https://x.com/owner/status/100").is_err());
        assert!(classify("https://user:password@x.com/owner").is_err());
    }
    #[test]
    fn filters_drop_only_skipped_reposts_and_keep_every_media_type() {
        let post = |id: &str, is_repost: bool, kinds: &[&str]| parse::Tweet {
            tweet_id: id.into(),
            is_repost,
            media: kinds
                .iter()
                .map(|kind| parse::Media {
                    r#type: (*kind).into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let tweets = vec![
            post("1", false, &["photo", "video"]),
            post("2", true, &["photo"]),
            post("3", false, &[]),
        ];
        let filtered = filter(tweets.clone(), &Request::default());
        assert_eq!(filtered.len(), 2, "the repost is skipped by default");
        assert_eq!(filtered[0].media.len(), 2);
        assert_eq!(filtered[1].tweet_id, "3", "text-only posts stay");
        let request = Request {
            retweets: Reposts::Include,
            ..Request::default()
        };
        assert_eq!(filter(tweets, &request).len(), 3);
    }
}
