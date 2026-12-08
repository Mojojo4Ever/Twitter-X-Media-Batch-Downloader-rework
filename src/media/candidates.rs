//! Media items read from X responses, and choosing which URL to download.
use std::{collections::HashSet, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::accounts::profile::{account_image_url, account_string, non_empty_or};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaCandidate {
    pub url: String,
    pub media_type: String,
    pub tweet_id: String,
    pub tweet_url: String,
    pub username: String,
    pub author_name: String,
    pub author_verified: bool,
    pub author_avatar_url: String,
    pub author_avatar_square: bool,
    pub alt_text: String,
    pub quotes: u64,
    pub bookmarks: u64,
    pub is_repost: bool,
    pub is_reply: bool,
    pub is_quote: bool,
    pub reposted_by: String,
    pub tweet_text: String,
    pub created_at: String,
    pub source: String,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    pub replies: u64,
    pub retweets: u64,
    pub likes: u64,
    pub views: u64,
    pub preview_url: String,
    pub thumb_url: String,
    pub variants: Vec<VideoVariant>,
    pub image_variants: Vec<ImageVariant>,
    pub status: String,
    pub saved_path: String,
    pub saved_bytes: u64,
    pub saved_sha256: String,
    pub integrity_error: String,
    pub media_index: usize,
    pub is_new: bool,
    pub gif_output_path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoVariant {
    pub url: String,
    pub bitrate: u64,
    pub resolution: String,
    pub height: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageVariant {
    pub name: String,
    pub url: String,
}

pub(crate) fn collect_media(response: &Value) -> Vec<MediaCandidate> {
    let account_name = response
        .get("account")
        .and_then(|value| value.get("username"))
        .and_then(Value::as_str)
        .unwrap_or("account");
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for tweet in response["tweets"].as_array().into_iter().flatten() {
        let tweet_id = tweet
            .get("tweet_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let tweet_url = tweet.get("url").and_then(Value::as_str).unwrap_or_default();
        let username = tweet
            .get("author")
            .and_then(|value| value.get("username"))
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .unwrap_or(account_name);
        let author_name = tweet
            .get("author")
            .and_then(|value| value.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(username);
        let stats = tweet.get("stats").unwrap_or(&Value::Null);
        let replies = number(stats, "replies");
        let retweets = number(stats, "retweets");
        let likes = number(stats, "likes");
        let views = number(stats, "views");
        let tweet_text = tweet
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let created_at = tweet
            .get("created_at")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let source = tweet
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let post_start = candidates.len();
        if tweet
            .get("media")
            .and_then(Value::as_array)
            .is_none_or(|media| media.is_empty())
            && !tweet_text.trim().is_empty()
            && !tweet_id.is_empty()
        {
            candidates.push(MediaCandidate {
                url: format!("text://post/{tweet_id}"),
                media_type: "text".into(),
                tweet_id: tweet_id.into(),
                tweet_url: tweet_url.into(),
                username: username.into(),
                author_name: author_name.into(),
                tweet_text: tweet_text.into(),
                created_at: created_at.into(),
                source: source.into(),
                replies,
                retweets,
                likes,
                views,
                status: "Ready".into(),
                media_index: candidates.len(),
                ..Default::default()
            });
        }
        for media in tweet
            .get("media")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let variants = video_variants(media);
            let image_variants = image_variants(media);
            let Some(url) = best_media_url(media) else {
                continue;
            };
            if !seen.insert(url.clone()) {
                continue;
            }
            candidates.push(MediaCandidate {
                url,
                media_type: media
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("media")
                    .to_owned(),
                tweet_id: tweet_id.to_owned(),
                tweet_url: tweet_url.to_owned(),
                username: username.to_owned(),
                author_name: author_name.to_owned(),
                author_verified: tweet.get("author").is_some_and(|author| {
                    author
                        .get("blue_verified")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                        || author
                            .get("verified")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                }),
                tweet_text: tweet_text.to_owned(),
                created_at: created_at.to_owned(),
                source: source.to_owned(),
                width: media
                    .get("width")
                    .and_then(Value::as_u64)
                    .or_else(|| media.get("sizes")?.get("original")?.get("w")?.as_u64())
                    .unwrap_or_default() as u32,
                height: media
                    .get("height")
                    .and_then(Value::as_u64)
                    .or_else(|| media.get("sizes")?.get("original")?.get("h")?.as_u64())
                    .unwrap_or_default() as u32,
                duration_ms: number(media, "duration_ms"),
                alt_text: media
                    .get("alt_text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                replies,
                retweets,
                likes,
                views,
                preview_url: detail_preview_url(media, &image_variants),
                thumb_url: thumb_url(media, &image_variants),
                variants,
                image_variants,
                status: "Ready".into(),
                saved_path: String::new(),
                media_index: candidates.len(),
                is_new: false,
                gif_output_path: String::new(),
                ..Default::default()
            });
        }
        for item in &mut candidates[post_start..] {
            let author = tweet.get("author").unwrap_or(&Value::Null);
            let account = response.get("account").unwrap_or(&Value::Null);
            let profile = if account_string(account, &["username", "screen_name"])
                .eq_ignore_ascii_case(&item.username)
            {
                account
            } else {
                &Value::Null
            };
            item.author_avatar_url = non_empty_or(
                account_image_url(
                    author,
                    &[
                        "avatar",
                        "profile_image",
                        "profile_image_url_https",
                        "profile_image_url",
                    ],
                    "avatar_variants",
                ),
                account_image_url(
                    profile,
                    &[
                        "avatar",
                        "profile_image",
                        "profile_image_url_https",
                        "profile_image_url",
                    ],
                    "avatar_variants",
                ),
            );
            item.author_avatar_square = non_empty_or(
                account_string(author, &["profile_image_shape"]),
                account_string(profile, &["profile_image_shape"]),
            )
            .eq_ignore_ascii_case("square");
            item.quotes = number(stats, "quotes");
            item.bookmarks = number(stats, "bookmarks");
            let flag = |key| tweet.get(key).and_then(Value::as_bool).unwrap_or(false);
            item.is_repost = flag("is_repost");
            item.is_reply = flag("is_reply");
            item.is_quote = flag("is_quote");
            item.reposted_by = tweet
                .get("reposted_by")
                .and_then(|value| value.get("username"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into();
        }
    }
    candidates
}

/// Recover newly exposed fields from the original response without touching saved paths.
pub(crate) fn restore_preview_details(media: &mut [MediaCandidate], response: &str) {
    let Ok(data) = serde_json::from_str::<Value>(response) else {
        return;
    };
    let details = collect_media(&data)
        .into_iter()
        .map(|item| (crate::media::identity::key(&item), item))
        .collect::<std::collections::HashMap<_, _>>();
    for item in media {
        if let Some(detail) = details.get(&crate::media::identity::key(item)) {
            if !detail.author_avatar_url.is_empty() {
                item.author_avatar_url.clone_from(&detail.author_avatar_url);
                item.author_avatar_square = detail.author_avatar_square;
            }
            if !detail.alt_text.is_empty() {
                item.alt_text.clone_from(&detail.alt_text);
            }
            item.quotes = detail.quotes;
            item.bookmarks = detail.bookmarks;
            item.is_repost = detail.is_repost;
            item.is_reply = detail.is_reply;
            item.is_quote = detail.is_quote;
            item.reposted_by.clone_from(&detail.reposted_by);
        }
    }
}

fn best_media_url(media: &Value) -> Option<String> {
    let variants = video_variants(media);
    if !variants.is_empty() {
        return choose_video_variant(&variants, "highest").map(|item| item.url.clone());
    }
    choose_image_variant(&image_variants(media), "original")
        .map(|variant| variant.url.clone())
        .or_else(|| {
            media
                .get("thumbnail")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

fn video_variants(media: &Value) -> Vec<VideoVariant> {
    media
        .get("variants")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|variant| {
            variant
                .get("content_type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind == "video/mp4")
        })
        .filter_map(|variant| {
            let url = variant.get("url")?.as_str()?.to_owned();
            let resolution = variant
                .get("resolution")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let height = resolution
                .split_once('x')
                .and_then(|(_, height)| height.parse::<u32>().ok())
                .unwrap_or_default();
            Some(VideoVariant {
                url,
                bitrate: variant
                    .get("bitrate")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                resolution,
                height,
            })
        })
        .collect()
}

fn image_variants(media: &Value) -> Vec<ImageVariant> {
    let mut variants = Vec::new();
    if let Some(thumbs) = media.get("thumbs").and_then(Value::as_array) {
        for thumb in thumbs {
            let Some(url) = thumb.get("url").and_then(Value::as_str) else {
                continue;
            };
            variants.push(ImageVariant {
                name: thumb
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
                url: url.to_owned(),
            });
        }
    }
    if let Some(sizes) = media.get("sizes").and_then(Value::as_object) {
        for (name, size) in sizes {
            if let Some(url) = size.get("url").and_then(Value::as_str) {
                variants.push(ImageVariant {
                    name: name.to_ascii_lowercase(),
                    url: url.to_owned(),
                });
            }
        }
    }
    if let Some(base_url) = media.get("thumbnail").and_then(Value::as_str).or_else(|| {
        let is_video = media
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind == "video" || kind == "animated_gif" || kind == "gif");
        (!is_video)
            .then(|| media.get("url").and_then(Value::as_str))
            .flatten()
    }) {
        for name in ["360x360", "small", "medium", "large", "orig"] {
            if !variants.iter().any(|variant| variant.name == name) {
                variants.push(ImageVariant {
                    name: name.to_owned(),
                    url: image_url_with_size(base_url, name),
                });
            }
        }
    }
    variants
}

pub(crate) fn image_url_with_size(raw_url: &str, size: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(raw_url) else {
        return raw_url.to_owned();
    };
    if url.host_str() != Some("pbs.twimg.com") {
        return raw_url.to_owned();
    }
    let pairs = url
        .query_pairs()
        .filter(|(key, _)| key != "name")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect::<Vec<_>>();
    {
        let mut query = url.query_pairs_mut();
        query.clear();
        for (key, value) in pairs {
            query.append_pair(&key, &value);
        }
        query.append_pair("name", size);
    }
    url.to_string()
}

pub(crate) fn detail_preview_url(media: &Value, variants: &[ImageVariant]) -> String {
    let is_video = media
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind == "video" || kind == "animated_gif");
    if is_video {
        return media
            .get("thumbnail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
    }
    choose_image_variant(variants, "original")
        .map(|variant| variant.url.clone())
        .or_else(|| {
            media
                .get("thumbnail")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

pub(crate) fn photo_preview_url(item: &MediaCandidate) -> String {
    let source = selected_media_url(item, "highest", "original");
    image_url_with_size(
        if source.is_empty() {
            &item.preview_url
        } else {
            &source
        },
        "orig",
    )
}

pub(crate) fn thumb_url(media: &Value, variants: &[ImageVariant]) -> String {
    let thumb = variants
        .iter()
        .find(|variant| variant.name == "360x360")
        .or_else(|| variants.iter().find(|variant| variant.name == "small"));
    thumb
        .map(|variant| variant.url.clone())
        .or_else(|| {
            media
                .get("thumbnail")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| {
            media
                .get("url")
                .and_then(Value::as_str)
                .map(fallback_thumbnail_url)
        })
        .unwrap_or_default()
}

pub fn thumbnail_url(item: &MediaCandidate) -> String {
    item.image_variants
        .iter()
        .find(|variant| variant.name == "360x360")
        .or_else(|| {
            item.image_variants
                .iter()
                .find(|variant| variant.name == "small")
        })
        .map(|variant| variant.url.clone())
        .unwrap_or_else(|| {
            fallback_thumbnail_url(if item.thumb_url.is_empty() {
                &item.url
            } else {
                &item.thumb_url
            })
        })
}

pub(crate) fn fallback_thumbnail_url(raw_url: &str) -> String {
    let Ok(url) = reqwest::Url::parse(raw_url) else {
        return raw_url.to_owned();
    };
    if url.host_str() == Some("video.twimg.com")
        && url.path().starts_with("/tweet_video/")
        && let Some(video_id) = Path::new(url.path())
            .file_stem()
            .and_then(|value| value.to_str())
    {
        return format!(
            "https://pbs.twimg.com/tweet_video_thumb/{video_id}?format=jpg&name=360x360"
        );
    }
    if url.host_str() == Some("pbs.twimg.com") && url.path().starts_with("/media/") {
        return image_url_with_size(raw_url, "360x360");
    }
    raw_url.to_owned()
}

fn choose_image_variant<'a>(variants: &'a [ImageVariant], size: &str) -> Option<&'a ImageVariant> {
    let target = match size {
        "large" => "large",
        "medium" => "medium",
        "small" => "small",
        _ => "orig",
    };
    variants
        .iter()
        .find(|variant| variant.name == target)
        .or_else(|| {
            let fallback_order: &[&str] = match target {
                "small" => &["medium", "large", "orig", "original"],
                "medium" => &["large", "small", "orig", "original"],
                "large" => &["orig", "original", "medium", "small"],
                _ => &["original", "large", "medium", "small"],
            };
            fallback_order
                .iter()
                .find_map(|name| variants.iter().find(|variant| variant.name == *name))
        })
}

fn variant_height(variant: &VideoVariant) -> u32 {
    if variant.height > 0 {
        return variant.height;
    }
    if variant.bitrate >= 2_000_000 {
        1080
    } else if variant.bitrate >= 900_000 {
        720
    } else if variant.bitrate >= 450_000 {
        480
    } else {
        360
    }
}

fn choose_video_variant<'a>(
    variants: &'a [VideoVariant],
    quality: &str,
) -> Option<&'a VideoVariant> {
    let highest = || variants.iter().max_by_key(|item| item.bitrate);
    let lowest = || variants.iter().min_by_key(|item| item.bitrate);
    let cap = match quality {
        "720p" => Some(720),
        "480p" => Some(480),
        "360p" => Some(360),
        "lowest" => return lowest(),
        _ => return highest(),
    }?;
    variants
        .iter()
        .min_by_key(|item| (variant_height(item).abs_diff(cap), item.bitrate))
}

pub fn selected_media_url(item: &MediaCandidate, video_quality: &str, image_size: &str) -> String {
    if item.media_type == "video" || item.media_type == "animated_gif" {
        choose_video_variant(&item.variants, video_quality)
            .map(|variant| variant.url.clone())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| item.url.clone())
    } else {
        choose_image_variant(&item.image_variants, image_size)
            .map(|variant| variant.url.clone())
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| item.url.clone())
    }
}

#[cfg(test)]
mod preview_details_tests {
    use super::*;
    use crate::ui::models::to_ui_rows;
    use serde_json::json;
    #[test]
    fn preview_details_cover_media_text_reposts_and_legacy_archives() {
        let response = json!({"account":{"username":"demo"},"tweets":[
            {"tweet_id":"1","text":"Photo","author":{"username":"author","avatar":"https://pbs.twimg.com/profile_images/author.jpg","profile_image_shape":"Square"},"is_repost":true,"reposted_by":{"username":"demo"},"stats":{"quotes":7,"bookmarks":12},"media":[{"type":"photo","url":"https://pbs.twimg.com/media/test.jpg","alt_text":"A mountain at sunrise"}]},
            {"tweet_id":"2","text":"Text only","stats":{"quotes":3,"bookmarks":4},"media":[]}
        ]});
        let items = collect_media(&response);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].alt_text, "A mountain at sunrise");
        assert_eq!((items[0].quotes, items[0].bookmarks), (7, 12));
        assert!(items[0].is_repost);
        assert_eq!(
            items[0].author_avatar_url,
            "https://pbs.twimg.com/profile_images/author.jpg"
        );
        assert!(items[0].author_avatar_square);
        assert_eq!(items[0].reposted_by, "demo");
        assert_eq!((items[1].quotes, items[1].bookmarks), (3, 4));
        let mut legacy = items.clone();
        legacy[0].alt_text.clear();
        legacy[0].author_avatar_url.clear();
        legacy[0].quotes = 0;
        legacy[0].bookmarks = 0;
        legacy[0].saved_path = "keep.jpg".into();
        legacy[0].status = "Saved".into();
        legacy[0].media_index = 42;
        restore_preview_details(&mut legacy, &response.to_string());
        assert_eq!(legacy[0].alt_text, items[0].alt_text);
        assert_eq!(legacy[0].author_avatar_url, items[0].author_avatar_url);
        assert_eq!(legacy[0].quotes, 7);
        assert_eq!(legacy[0].saved_path, "keep.jpg");
        assert_eq!(legacy[0].media_index, 42);
        assert_eq!(legacy[0].status, "Saved");
        let rows = to_ui_rows(&legacy);
        assert_eq!(rows[0].quotes, "7");
        assert_eq!(rows[0].bookmarks, "12");
        assert!(rows[0].is_repost);
        assert_eq!(rows[0].author_avatar_url, items[0].author_avatar_url);
        assert!(rows[0].author_avatar_square);
    }

    #[test]
    fn author_avatars_use_the_matching_author_in_mixed_and_legacy_responses() {
        let response = json!({"account":{"username":"owner", "avatar":"https://example.com/owner.jpg"},"tweets":[
            {"tweet_id":"1", "text":"owner post", "media":[]},
            {"tweet_id":"2", "text":"liked post", "author":{"username":"other", "profile_image_url_https":"https://example.com/other.jpg"}, "media":[]},
            {"tweet_id":"3", "text":"no avatar", "author":{"username":"third"}, "media":[]}
        ]});
        let media = collect_media(&response);
        assert_eq!(media[0].author_avatar_url, "https://example.com/owner.jpg");
        assert_eq!(media[1].author_avatar_url, "https://example.com/other.jpg");
        assert!(
            media[2].author_avatar_url.is_empty(),
            "Likes must not inherit the signed-in account's avatar"
        );
        let old: MediaCandidate =
            serde_json::from_str(r#"{"username":"old","media_type":"photo"}"#).unwrap();
        assert!(old.author_avatar_url.is_empty());
    }
}
