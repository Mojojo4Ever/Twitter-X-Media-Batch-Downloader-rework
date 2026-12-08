//! Turns X's GraphQL responses ([`super::x`]) into the app's accounts and
//! posts. Their JSON form is what fetches return and history keeps, so field
//! names and meanings here must not change; `golden.rs` checks them.

use super::error::{ErrorKind, ExtractError, Result};
use super::loose::read;
use super::x;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use url::Url;

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// An image at a named size.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sized {
    pub name: &'static str,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Account {
    pub id: String,
    pub username: String,
    pub name: String,
    pub bio: String,
    pub avatar: String,
    pub avatar_variants: Vec<Sized>,
    pub banner: String,
    pub banner_variants: Vec<Sized>,
    pub location: String,
    pub url: String,
    pub created_at: String,
    /// Left out of account search results when X sends no number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followers: Option<u64>,
    pub following: u64,
    pub tweets: u64,
    pub media_count: u64,
    pub listed: u64,
    pub favourites_count: u64,
    pub protected: bool,
    pub verified: bool,
    pub blue_verified: bool,
    pub identity_verified: bool,
    pub business_account: bool,
    pub profile_image_shape: String,
    pub highlights_count: u64,
    pub can_dm: bool,
    pub can_media_tag: bool,
}

/// A post's author, or the account that reposted it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Author {
    pub user_id: String,
    pub username: String,
    pub name: String,
    pub avatar: String,
    pub avatar_variants: Vec<Sized>,
    pub verified: bool,
    pub blue_verified: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Tweet {
    pub tweet_id: String,
    pub url: String,
    pub text: String,
    pub lang: String,
    pub created_at: String,
    pub source: String,
    pub sensitive: bool,
    /// The post was reposted by `reposted_by`; the rest is the original.
    pub is_repost: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reposted_by: Option<Author>,
    pub is_reply: bool,
    pub is_quote: bool,
    pub conversation_id: String,
    pub is_translatable: bool,
    pub edits_remaining: u64,
    pub editable_until: String,
    pub author: Author,
    pub stats: Stats,
    pub media: Vec<Media>,
    pub hashtags: Vec<String>,
    pub mentions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stats {
    pub likes: u64,
    pub retweets: u64,
    pub replies: u64,
    pub quotes: u64,
    pub bookmarks: u64,
    pub views: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Media {
    /// `photo`, `video` or `animated_gif`.
    pub r#type: String,
    pub media_id: String,
    pub media_key: String,
    pub thumbnail: String,
    pub expanded_url: String,
    pub display_url: String,
    pub availability: String,
    pub monetizable: bool,
    pub width: u64,
    pub height: u64,
    pub alt_text: String,
    pub sizes: BTreeMap<String, Size>,
    pub thumbs: Vec<Sized>,
    pub variants: Vec<Variant>,
    pub aspect_ratio: Vec<Value>,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Size {
    pub w: u64,
    pub h: u64,
    pub resize: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Variant {
    pub url: String,
    pub content_type: String,
    pub bitrate: u64,
    /// Such as `1280x720`, from the URL; empty for playlists.
    pub resolution: String,
}

fn avatar_url(value: &str) -> String {
    let Some((stem, extension)) = value.rsplit_once('.') else {
        return value.into();
    };
    let stem = ["_mini", "_normal", "_bigger", "_200x200", "_400x400"]
        .iter()
        .find_map(|suffix| stem.strip_suffix(suffix))
        .unwrap_or(stem);
    format!("{stem}.{extension}")
}
fn avatar_variants(value: &str) -> Vec<Sized> {
    if value.is_empty() {
        return vec![];
    }
    let Some((stem, extension)) = value.rsplit_once('.') else {
        return vec![];
    };
    [
        ("mini", "_mini"),
        ("normal", "_normal"),
        ("bigger", "_bigger"),
        ("200x200", "_200x200"),
        ("400x400", "_400x400"),
        ("orig", ""),
    ]
    .into_iter()
    .map(|(name, suffix)| Sized {
        name,
        url: format!("{stem}{suffix}.{extension}"),
    })
    .collect()
}

fn banner_variants(value: &str) -> Vec<Sized> {
    if value.is_empty() {
        return vec![];
    }
    let base = value.trim_end_matches('/');
    [
        "300x100",
        "600x200",
        "1500x500",
        "mobile",
        "mobile_retina",
        "web",
        "web_retina",
        "ipad",
        "ipad_retina",
        "orig",
    ]
    .into_iter()
    .map(|name| Sized {
        name,
        url: if name == "orig" {
            base.to_owned()
        } else {
            format!("{base}/{name}")
        },
    })
    .collect()
}

/// Reads the account of a user lookup's response.
pub fn profile(body: &Value) -> Result<Account> {
    account(&read::<x::UserBody>(body).data.user.result, false)
}

/// The account id a user lookup's response is about, or `""`.
pub fn profile_id(body: &Value) -> String {
    read::<x::UserBody>(body).data.user.result.rest_id.0.clone()
}

/// Reads an account. `search` leaves `followers` out when X sends no number,
/// as in account search results.
fn account(user: &x::User, search: bool) -> Result<Account> {
    if user.rest_id.is_empty() || user.__typename == "UserUnavailable" {
        return Err(ExtractError::new(
            ErrorKind::UserNotFound,
            "Account is unavailable",
        ));
    }
    let legacy = &user.legacy;
    let core = &user.core;
    let avatar = avatar_url(user.avatar.image_url.or(&legacy.profile_image_url_https));
    let banner = legacy.profile_banner_url.as_str();
    let website = legacy
        .entities
        .url
        .urls
        .first()
        .map(|url| &url.expanded_url)
        .cloned()
        .unwrap_or_default();
    Ok(Account {
        id: user.rest_id.0.clone(),
        username: core.screen_name.or(&legacy.screen_name).into(),
        name: core.name.or(&legacy.name).into(),
        bio: legacy.description.0.clone(),
        avatar_variants: avatar_variants(&avatar),
        avatar,
        banner: banner.into(),
        banner_variants: banner_variants(banner),
        location: user.location.location.or(&legacy.location).into(),
        url: website.or(&legacy.url).into(),
        created_at: core.created_at.or(&legacy.created_at).into(),
        followers: (!search || legacy.followers_count.numeric)
            .then_some(legacy.followers_count.value),
        following: legacy.friends_count.value,
        tweets: legacy.statuses_count.value,
        media_count: legacy.media_count.value,
        listed: legacy.listed_count.value,
        favourites_count: legacy.favourites_count.value,
        protected: user.privacy.protected.0 || legacy.protected.0,
        verified: user.verification.verified.0 || legacy.verified.0,
        blue_verified: user.is_blue_verified.0,
        identity_verified: user.verification_info.is_identity_verified.0,
        business_account: user.business_account.0,
        profile_image_shape: user.profile_image_shape.0.clone(),
        highlights_count: user.highlights_info.highlighted_tweets.value,
        can_dm: user.dm_permissions.can_dm.0,
        can_media_tag: user.media_permissions.can_media_tag.0,
    })
}

fn author(user: &x::User) -> Author {
    let avatar = avatar_url(
        user.avatar
            .image_url
            .or(&user.legacy.profile_image_url_https),
    );
    Author {
        user_id: user.rest_id.0.clone(),
        username: user.core.screen_name.or(&user.legacy.screen_name).into(),
        name: user.core.name.or(&user.legacy.name).into(),
        avatar_variants: avatar_variants(&avatar),
        avatar,
        verified: user.verification.verified.0 || user.legacy.verified.0,
        blue_verified: user.is_blue_verified.0,
    }
}

pub fn sized_photo(value: &str, size: &str) -> String {
    let Ok(mut url) = Url::parse(value) else {
        return value.into();
    };
    let path = url.path().to_owned();
    let (path, extension) = path
        .rsplit_once('.')
        .filter(|(_, ext)| ext.len() <= 5 && !ext.contains('/'))
        .unwrap_or((&path, "jpg"));
    let retained: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key != "format" && key != "name")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.set_path(path);
    url.set_query(None);
    url.query_pairs_mut()
        .append_pair("format", extension)
        .append_pair("name", size)
        .extend_pairs(retained);
    url.into()
}
fn video_url(value: &str) -> String {
    let Ok(mut url) = Url::parse(value) else {
        return value.into();
    };
    let retained: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key != "tag")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.set_query(None);
    if !retained.is_empty() {
        url.query_pairs_mut().extend_pairs(retained);
    }
    url.into()
}
fn resolution(value: &str) -> &str {
    value
        .split('/')
        .find(|part| {
            part.split_once('x').is_some_and(|(w, h)| {
                !w.is_empty()
                    && !h.is_empty()
                    && w.bytes().all(|c| c.is_ascii_digit())
                    && h.bytes().all(|c| c.is_ascii_digit())
            })
        })
        .unwrap_or_default()
}
fn media(raw: &x::Media) -> Media {
    let image = raw.media_url_https.as_str();
    let thumbs = if image.is_empty() {
        vec![]
    } else {
        [
            "thumb",
            "small",
            "medium",
            "large",
            "360x360",
            "4096x4096",
            "orig",
        ]
        .into_iter()
        .map(|name| Sized {
            name,
            url: sized_photo(image, name),
        })
        .collect()
    };
    let video = &raw.video_info;
    Media {
        r#type: raw.r#type.0.clone(),
        media_id: raw.id_str.0.clone(),
        media_key: raw.media_key.0.clone(),
        thumbnail: image.into(),
        expanded_url: raw.expanded_url.0.clone(),
        display_url: raw.display_url.0.clone(),
        availability: raw.ext_media_availability.status.0.clone(),
        monetizable: raw.additional_media_info.monetizable.0,
        width: raw.original_info.width.value,
        height: raw.original_info.height.value,
        alt_text: raw.ext_alt_text.0.clone(),
        sizes: raw
            .sizes
            .0
            .iter()
            .map(|(name, size)| {
                let size = Size {
                    w: size.w.value,
                    h: size.h.value,
                    resize: size.resize.0.clone(),
                    url: sized_photo(image, name),
                };
                (name.clone(), size)
            })
            .collect(),
        thumbs,
        variants: video
            .variants
            .iter()
            .map(|variant| {
                let url = video_url(variant.url.as_str());
                Variant {
                    resolution: resolution(&url).into(),
                    url,
                    content_type: variant.content_type.0.clone(),
                    bitrate: variant.bitrate.value,
                }
            })
            .collect(),
        aspect_ratio: video.aspect_ratio.0.clone(),
        duration_ms: video.duration_millis.value,
    }
}

fn strip_html(value: &str) -> String {
    let mut inside = false;
    value
        .chars()
        .filter(|c| match c {
            '<' => {
                inside = true;
                false
            }
            '>' => {
                inside = false;
                false
            }
            _ => !inside,
        })
        .collect()
}
/// The post itself when X wraps it with visibility results.
fn unwrap_tweet(raw: &x::Tweet) -> Option<&x::Tweet> {
    if raw.__typename == "TweetWithVisibilityResults" {
        raw.tweet.get()
    } else {
        Some(raw)
    }
}

fn tweet(raw: &x::Tweet) -> Option<Tweet> {
    let raw = unwrap_tweet(raw)?;
    let legacy = &raw.legacy;
    let id = legacy.id_str.or(&raw.rest_id);
    if id.is_empty() {
        return None;
    }
    let author = author(&raw.core.user_results.result);
    let medias = if legacy.extended_entities.media.is_empty() {
        &legacy.entities.media
    } else {
        &legacy.extended_entities.media
    };
    let editable_until = raw
        .edit_control
        .editable_until_msecs
        .as_str()
        .parse::<i64>()
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| date.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();
    Some(Tweet {
        tweet_id: id.into(),
        url: format!(
            "https://x.com/{}/status/{id}",
            if author.username.is_empty() {
                "i"
            } else {
                &author.username
            }
        ),
        text: raw
            .note_tweet
            .note_tweet_results
            .result
            .text
            .or(&legacy.full_text)
            .into(),
        lang: legacy.lang.0.clone(),
        created_at: legacy.created_at.0.clone(),
        source: strip_html(raw.source.or(&legacy.source)),
        sensitive: legacy.possibly_sensitive.0,
        is_repost: false,
        reposted_by: None,
        is_reply: !legacy.in_reply_to_status_id_str.is_empty(),
        is_quote: legacy.is_quote_status.0,
        conversation_id: legacy.conversation_id_str.0.clone(),
        is_translatable: raw.is_translatable.0,
        edits_remaining: raw.edit_control.edits_remaining.value,
        editable_until,
        author,
        stats: Stats {
            likes: legacy.favorite_count.value,
            retweets: legacy.retweet_count.value,
            replies: legacy.reply_count.value,
            quotes: legacy.quote_count.value,
            bookmarks: legacy.bookmark_count.value,
            views: raw.views.count.value,
        },
        media: medias.iter().map(media).collect(),
        hashtags: legacy
            .entities
            .hashtags
            .iter()
            .map(|tag| tag.text.0.clone())
            .collect(),
        mentions: legacy
            .entities
            .user_mentions
            .iter()
            .map(|mention| mention.screen_name.0.clone())
            .collect(),
    })
}

/// A post entry. A repost becomes its original post, marked as reposted.
fn item_tweet(item: &x::ItemContent) -> Option<Tweet> {
    if item.item_type != "TimelineTweet" {
        return None;
    }
    let raw = unwrap_tweet(item.tweet_results.result.get()?)?;
    let mut result = tweet(raw)?;
    if let Some(mut original) = raw
        .legacy
        .retweeted_status_result
        .result
        .get()
        .and_then(tweet)
    {
        original.is_repost = true;
        original.reposted_by = Some(result.author);
        result = original;
    }
    Some(result)
}

fn module_tweet(item: &x::ModuleItem) -> Option<Tweet> {
    item_tweet(&item.content.item_content).or_else(|| item_tweet(&item.item.item_content))
}

fn entries(content: &x::Content, output: &mut Vec<Tweet>, cursor: &mut String) {
    if content.promoted_metadata.0 {
        return;
    }
    match content.entry_type.as_str() {
        "TimelineTimelineItem" => output.extend(item_tweet(&content.item_content)),
        "TimelineTimelineModule" => output.extend(content.items.iter().filter_map(module_tweet)),
        "TimelineTimelineCursor" if content.cursor_type == "Bottom" => {
            *cursor = content.value.0.clone()
        }
        _ => {}
    }
}

/// Reads a page of posts, its bottom cursor, and whether there may be more.
pub fn timeline(body: &Value) -> Result<(Vec<Tweet>, String, bool)> {
    let instructions = [
        "/data/user/result/timeline/timeline/instructions",
        "/data/user/result/timeline_v2/timeline/instructions",
        "/data/bookmark_timeline_v2/timeline/instructions",
        "/data/search_by_raw_query/search_timeline/timeline/instructions",
    ]
    .into_iter()
    .find_map(|path| body.pointer(path).filter(|value| value.is_array()))
    .ok_or_else(|| ExtractError::other("Timeline is missing or inaccessible"))?;
    let instructions =
        super::loose::List::<x::Instruction>::deserialize(instructions).unwrap_or_default();
    let mut output = Vec::new();
    let mut cursor = String::new();
    for instruction in instructions.iter() {
        match instruction.r#type.as_str() {
            "TimelineAddEntries" => {
                for entry in instruction.entries.iter() {
                    entries(&entry.content, &mut output, &mut cursor);
                }
            }
            "TimelinePinEntry" | "TimelineReplaceEntry" => {
                entries(&instruction.entry.content, &mut output, &mut cursor)
            }
            "TimelineAddToModule" => {
                output.extend(instruction.module_items.iter().filter_map(module_tweet))
            }
            _ => {}
        }
    }
    let mut seen = HashSet::new();
    output.retain(|tweet| seen.insert(tweet.tweet_id.clone()));
    let has_more = !cursor.is_empty() && !output.is_empty();
    Ok((output, cursor, has_more))
}

/// Reads a page of account search results and its bottom cursor.
///
/// X nests the results at varying depths, so this walks the JSON for every
/// `user_results`, skipping posts and ads, and reads each as an account.
pub fn search_accounts(body: &Value) -> Result<(Vec<Account>, String)> {
    let instructions = body
        .pointer("/data/search_by_raw_query/search_timeline/timeline/instructions")
        .and_then(Value::as_array)
        .ok_or_else(|| ExtractError::other("Account search timeline is missing or inaccessible"))?;
    fn walk(
        node: &Value,
        output: &mut Vec<Account>,
        seen: &mut HashSet<String>,
        cursor: &mut String,
    ) {
        match node {
            Value::Array(array) => {
                for child in array {
                    walk(child, output, seen, cursor);
                }
            }
            Value::Object(object) => {
                if node["itemType"] == "TimelineTweet" || !node["promotedMetadata"].is_null() {
                    return;
                }
                if node["cursorType"] == "Bottom" {
                    *cursor = string(&node["value"]).into();
                }
                if let Some(user) = object.get("user_results") {
                    if let Ok(account) = account(&read::<x::User>(&user["result"]), true)
                        && !account.username.is_empty()
                        && seen.insert(account.id.clone())
                    {
                        output.push(account);
                    }
                    return;
                }
                for child in object.values() {
                    walk(child, output, seen, cursor);
                }
            }
            _ => {}
        }
    }
    let (mut output, mut seen, mut cursor) = (Vec::new(), HashSet::new(), String::new());
    for instruction in instructions {
        walk(instruction, &mut output, &mut seen, &mut cursor);
    }
    Ok((output, cursor))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn user(value: &Value) -> x::User {
        read(value)
    }

    pub fn account(user: &x::User, search: bool) -> Result<Account> {
        super::account(user, search)
    }
}
