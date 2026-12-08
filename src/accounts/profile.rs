//! Account profiles: reading them from X responses and showing them.

use crate::ui::runtime::Image;
use serde_json::{Value, json};

use crate::AccountProfile;
use crate::AppWindow;

use crate::media::images::{self as remote_images, Kind};

pub fn empty_account_profile() -> AccountProfile {
    AccountProfile {
        available: false,
        display_name: "".into(),
        username: "".into(),
        avatar_url: "".into(),
        avatar_image: Image::default(),
        has_avatar: false,
        avatar_square: false,
        banner_url: "".into(),
        banner_image: Image::default(),
        has_banner: false,
        verified: false,
        protected: false,
        bio: "".into(),
        location: "".into(),
        website_url: "".into(),
        website_label: "".into(),
        joined: "".into(),
        posts: "0".into(),
        following: "0".into(),
        followers: "0".into(),
        media: "0".into(),
    }
}

pub fn account_profile_from_json(json: &str) -> AccountProfile {
    let value = serde_json::from_str::<Value>(json).unwrap_or(Value::Null);
    let legacy_account = value.get("account").is_none();
    let account = value
        .get("account")
        .or_else(|| value.get("account_info"))
        .unwrap_or(&Value::Null);
    let author = first_tweet_author(&value);
    let account_username = if legacy_account {
        account_string(account, &["name", "username", "screen_name"])
    } else {
        account_string(account, &["username", "screen_name"])
    };
    let username = non_empty_or(
        account_username,
        account_string(author, &["username", "screen_name"]),
    );
    let account_display_name = if legacy_account {
        account_string(account, &["nick", "name"])
    } else {
        account_string(account, &["name", "nick"])
    };
    let display_name = non_empty_or(account_display_name, account_string(author, &["name"]));
    let display_name = if display_name.is_empty() {
        username.clone()
    } else {
        display_name
    };
    let avatar_shape = non_empty_or(
        account_string(account, &["profile_image_shape"]),
        account_string(author, &["profile_image_shape"]),
    );
    let website_url = account_string(account, &["url", "website"]);
    let website_url = normalize_website_url(&website_url);
    let website_label = website_url
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    let joined = account_string(account, &["created_at", "date"]);
    let avatar_url = non_empty_or(
        account_image_url(account, &["avatar", "profile_image"], "avatar_variants"),
        account_image_url(author, &["avatar", "profile_image"], "avatar_variants"),
    );
    let banner_url = non_empty_or(
        account_image_url(account, &["banner"], "banner_variants"),
        account_image_url(author, &["banner"], "banner_variants"),
    );
    let avatar_square = avatar_shape.eq_ignore_ascii_case("square");
    let avatar_image = remote_images::image(remote_images::avatar_kind(avatar_square), &avatar_url);
    let banner_image = remote_images::image(Kind::Banner, &banner_url);

    AccountProfile {
        available: !username.is_empty() || !display_name.is_empty(),
        display_name,
        username,
        avatar_url,
        has_avatar: avatar_image.size().width > 0,
        avatar_image,
        avatar_square,
        banner_url,
        has_banner: banner_image.size().width > 0,
        banner_image,
        verified: account
            .get("verified")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || account
                .get("blue_verified")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || author
                .get("verified")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            || author
                .get("blue_verified")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        protected: account
            .get("protected")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || author
                .get("protected")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        bio: account_string(account, &["bio", "description"]),
        location: account_string(account, &["location"]),
        website_url,
        website_label,
        joined: format_joined_date(&joined),
        posts: account_count(account, &["tweets", "statuses_count"]),
        following: account_count(account, &["following", "friends_count"]),
        followers: account_count(account, &["followers", "followers_count"]),
        media: account_count(account, &["media_count"]),
    }
}

pub(crate) fn apply_account_profile(app: &AppWindow, mut profile: AccountProfile) {
    let current = app.get_account_profile();
    if !profile.avatar_url.is_empty()
        && profile.avatar_url == current.avatar_url
        && profile.avatar_square == current.avatar_square
        && current.has_avatar
    {
        profile.avatar_image = current.avatar_image;
        profile.has_avatar = true;
    }
    if !profile.banner_url.is_empty()
        && profile.banner_url == current.banner_url
        && current.has_banner
    {
        profile.banner_image = current.banner_image;
        profile.has_banner = true;
    }
    app.set_account_profile(profile);
}

pub fn account_profile_username(json: &str) -> String {
    let value = serde_json::from_str::<Value>(json).unwrap_or(Value::Null);
    let legacy_account = value.get("account").is_none();
    let account_username = account_string(
        value
            .get("account")
            .or_else(|| value.get("account_info"))
            .unwrap_or(&Value::Null),
        if legacy_account {
            &["name", "username", "screen_name"]
        } else {
            &["username", "screen_name"]
        },
    );
    non_empty_or(
        account_username,
        account_string(first_tweet_author(&value), &["username", "screen_name"]),
    )
}

pub fn profile_image_url(json: &str, kind: &str, size: &str) -> Option<String> {
    let value: Value = serde_json::from_str(json).ok()?;
    let account = value
        .get("account")
        .or_else(|| value.get("account_info"))
        .unwrap_or(&Value::Null);
    let author = first_tweet_author(&value);
    let (keys, variants) = match kind {
        "avatar" => (&["avatar", "profile_image"][..], "avatar_variants"),
        "banner" => (&["banner"][..], "banner_variants"),
        _ => return None,
    };
    for source in [account, author] {
        if let Some(url) = source
            .get(variants)
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("name").and_then(Value::as_str) == Some(size))
            })
            .and_then(|item| item.get("url"))
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        {
            return Some(url.to_owned());
        }
    }
    let fallback = non_empty_or(
        account_image_url(account, keys, variants),
        account_image_url(author, keys, variants),
    );
    if fallback.is_empty() {
        return None;
    }
    let mut url = reqwest::Url::parse(&fallback).ok()?;
    if kind == "avatar" {
        resize_avatar(&mut url, size);
    } else {
        resize_banner(&mut url, size);
    }
    Some(url.to_string())
}

fn resize_avatar(url: &mut reqwest::Url, size: &str) {
    let path = url.path().to_owned();
    if let Some((stem, extension)) = path.rsplit_once('.') {
        let stem = ["_normal", "_bigger", "_mini", "_200x200", "_400x400"]
            .iter()
            .find_map(|suffix| stem.strip_suffix(suffix))
            .unwrap_or(stem);
        let suffix = if size == "orig" {
            String::new()
        } else {
            format!("_{size}")
        };
        url.set_path(&format!("{stem}{suffix}.{extension}"));
    }
}

fn resize_banner(url: &mut reqwest::Url, size: &str) {
    let path = url.path().trim_end_matches('/').to_owned();
    let base = ["/1500x500", "/600x200", "/300x100"]
        .iter()
        .find_map(|suffix| path.strip_suffix(suffix))
        .unwrap_or(&path);
    url.set_path(&if size == "orig" {
        base.to_owned()
    } else {
        format!("{base}/{size}")
    });
}

/// The full-size version of a profile avatar ("avatar") or banner shown at a reduced size.
pub fn original_profile_image_url(kind: &str, raw: &str) -> String {
    match reqwest::Url::parse(raw) {
        Ok(mut url) if url.host_str() == Some("pbs.twimg.com") => {
            if kind == "avatar" {
                resize_avatar(&mut url, "orig");
            } else {
                resize_banner(&mut url, "orig");
            }
            url.to_string()
        }
        _ => raw.to_owned(),
    }
}

pub(crate) fn account_string(account: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| {
            account
                .get(*key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

fn first_tweet_author(response: &Value) -> &Value {
    response
        .get("tweets")
        .and_then(Value::as_array)
        .and_then(|tweets| tweets.first())
        .and_then(|tweet| tweet.get("author"))
        .unwrap_or(&Value::Null)
}

pub(crate) fn non_empty_or(primary: String, fallback: String) -> String {
    if primary.is_empty() {
        fallback
    } else {
        primary
    }
}

fn account_count(account: &Value, keys: &[&str]) -> String {
    for key in keys {
        let Some(value) = account.get(*key) else {
            continue;
        };
        let count = value
            .as_u64()
            .or_else(|| value.as_i64().and_then(|value| u64::try_from(value).ok()))
            .or_else(|| value.as_str().and_then(|value| value.parse().ok()));
        if let Some(count) = count {
            return format_count(count);
        }
    }
    "0".to_owned()
}

pub(crate) fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(digit);
    }
    formatted
}

pub(crate) fn format_preview_date(value: &str) -> String {
    let parts = value.split_whitespace().collect::<Vec<_>>();
    if parts.len() == 6 && parts[0].len() == 3 && parts[3].len() == 8 {
        let day = parts[2].parse::<u32>().ok();
        if let Some(day) = day {
            let zone = if parts[4] == "+0000" {
                "UTC".to_owned()
            } else {
                format!("UTC{}", parts[4])
            };
            return format!(
                "{} {day}, {} · {} {zone}",
                parts[1],
                parts[5],
                parts[3].get(..5).unwrap_or(parts[3])
            );
        }
    }
    value.to_owned()
}

fn normalize_website_url(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        String::new()
    } else if value.starts_with("https://") || value.starts_with("http://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    }
}

fn format_joined_date(value: &str) -> String {
    let value = value.trim();
    let parts = value.split_whitespace().collect::<Vec<_>>();
    if parts.is_empty() {
        return String::new();
    }
    let (month, year) = if parts[0].len() >= 7 && parts[0].as_bytes().get(4) == Some(&b'-') {
        let month = parts[0]
            .get(5..7)
            .and_then(|value| value.parse::<usize>().ok())
            .and_then(month_name);
        let year = parts[0].get(..4).unwrap_or_default();
        (month, year)
    } else if parts.len() >= 3 && parts[0].len() == 3 {
        (Some(parts[1]), parts.last().copied().unwrap_or_default())
    } else if parts.len() == 2 {
        (Some(parts[0]), parts[1])
    } else {
        return value.to_owned();
    };
    match month {
        Some(month) if !year.is_empty() => format!("{month} {year}"),
        _ => value.to_owned(),
    }
}

fn month_name(month: usize) -> Option<&'static str> {
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(month.checked_sub(1)?)
    .copied()
}

pub(crate) fn account_image_url(
    account: &Value,
    direct_keys: &[&str],
    variants_key: &str,
) -> String {
    for key in direct_keys {
        if let Some(url) = account
            .get(*key)
            .and_then(Value::as_str)
            .filter(|url| !url.trim().is_empty())
        {
            return url.to_owned();
        }
    }
    account
        .get(variants_key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|variant| {
            variant
                .get("url")
                .and_then(Value::as_str)
                .filter(|url| !url.trim().is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

pub(crate) fn publish_account_preview(
    ui: crate::ui::runtime::Weak<AppWindow>,
    generation: i32,
    publish_results: bool,
    account: &Value,
    tweets: &[Value],
    previous: &mut Option<Value>,
) {
    if !publish_results {
        return;
    }
    let author = if account_string(account, &["username", "screen_name"]).is_empty() {
        if previous.as_ref().is_some_and(|payload| {
            !account_string(first_tweet_author(payload), &["username", "screen_name"]).is_empty()
        }) {
            return;
        }
        tweets
            .first()
            .and_then(|tweet| tweet.get("author"))
            .cloned()
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let payload = json!({"account": account, "tweets": [{"author": author}]});
    if previous.as_ref() == Some(&payload) {
        return;
    }
    *previous = Some(payload.clone());
    let json = payload.to_string();
    let _ = ui.upgrade_in_event_loop(move |app| {
        if !app.get_is_busy()
            || !app.get_is_extracting()
            || app.get_extraction_generation() != generation
        {
            return;
        }
        let profile = account_profile_from_json(&json);
        if !profile.available {
            return;
        }
        apply_account_profile(&app, profile);
    });
}

#[cfg(test)]
mod account_preview_tests {
    use super::*;
    use crate::ui::runtime::Model;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn first_page_starts_profile_images_before_media_and_preserves_decoded_images() {
        let app = AppWindow::new().unwrap();
        app.set_is_busy(true);
        app.set_is_extracting(true);
        app.set_extraction_generation(7);
        let loads = Rc::new(RefCell::new(Vec::new()));
        app.on_load_profile_images({
            let loads = loads.clone();
            let weak = app.as_weak();
            move || {
                let profile = weak.upgrade().unwrap().get_account_profile();
                loads
                    .borrow_mut()
                    .push((profile.avatar_url, profile.banner_url));
            }
        });
        let mut account = json!({"username":"owner","name":"Early profile","avatar":"https://example.invalid/avatar.png","banner":"https://example.invalid/banner.png","followers":42});
        let mut previous = None;
        publish_account_preview(app.as_weak(), 7, true, &account, &[], &mut previous);
        crate::ui::runtime::pump(&egui::Context::default());
        assert!(app.get_is_extracting());
        assert_eq!(app.get_media_items().row_count(), 0);
        assert_eq!(app.get_account_profile().display_name, "Early profile");
        assert_eq!(
            *loads.borrow(),
            [(
                "https://example.invalid/avatar.png".into(),
                "https://example.invalid/banner.png".into()
            )]
        );
        let mut profile = app.get_account_profile();
        let image = Image::from_rgba8(crate::ui::runtime::SharedPixelBuffer::new(4, 4));
        profile.avatar_image = image.clone();
        profile.has_avatar = true;
        profile.banner_image = image.clone();
        profile.has_banner = true;
        app.set_account_profile(profile);
        account["followers"] = json!(43);
        publish_account_preview(app.as_weak(), 7, true, &account, &[], &mut previous);
        crate::ui::runtime::pump(&egui::Context::default());
        assert_eq!(app.get_account_profile().avatar_image, image);
        assert_eq!(app.get_account_profile().banner_image, image);
        assert_eq!(app.get_account_profile().followers, "43");
        let count = loads.borrow().len();
        publish_account_preview(app.as_weak(), 7, true, &account, &[], &mut previous);
        crate::ui::runtime::pump(&egui::Context::default());
        assert_eq!(loads.borrow().len(), count);
        apply_account_profile(
            &app,
            account_profile_from_json(&json!({"account":account}).to_string()),
        );
        assert_eq!(app.get_account_profile().avatar_image, image);
        assert_eq!(app.get_account_profile().banner_image, image);
        assert_eq!(loads.borrow().len(), count);
    }

    #[test]
    fn background_finished_stale_and_unrelated_pages_cannot_replace_the_visible_account() {
        let app = AppWindow::new().unwrap();
        app.set_account_profile(AccountProfile {
            available: true,
            username: "visible".into(),
            ..Default::default()
        });
        app.set_is_busy(true);
        app.set_is_extracting(true);
        app.set_extraction_generation(9);
        let account = json!({"username":"other","avatar":"https://example.invalid/other.png"});
        for (publish, generation, extracting, busy) in [
            (false, 9, true, true),
            (true, 8, true, true),
            (true, 9, false, true),
            (true, 9, true, false),
        ] {
            app.set_is_extracting(extracting);
            app.set_is_busy(busy);
            publish_account_preview(app.as_weak(), generation, publish, &account, &[], &mut None);
            crate::ui::runtime::pump(&egui::Context::default());
            assert_eq!(app.get_account_profile().username, "visible");
        }
        app.set_is_busy(true);
        app.set_is_extracting(true);
        let mut previous = None;
        for handle in ["first_author", "later_author"] {
            publish_account_preview(
                app.as_weak(),
                9,
                true,
                &json!({}),
                &[json!({"author":{"username":handle}})],
                &mut previous,
            );
            crate::ui::runtime::pump(&egui::Context::default());
            assert_eq!(app.get_account_profile().username, "first_author");
        }
    }
}
