//! File and folder names built from the naming templates.
use std::path::{Path, PathBuf};

use crate::media::candidates::MediaCandidate;

/// The temporary file a download writes before it is complete.
pub(crate) fn part_file(path: &Path) -> PathBuf {
    path.with_extension(format!(
        "{}.part",
        path.extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or("bin")
    ))
}

pub(crate) fn media_filename(
    item: &MediaCandidate,
    index: usize,
    output_dir: &Path,
    template: &str,
) -> String {
    let extension = file_extension(item);
    let base = render_filename_stem(template, item, index);
    let mut name = format!("{base}.{extension}");
    let mut suffix = 1usize;
    while output_dir.join(&name).exists() || part_file(&output_dir.join(&name)).exists() {
        name = format!("{base} ({suffix}).{extension}");
        suffix += 1;
    }
    name
}

fn render_filename_stem(template: &str, item: &MediaCandidate, index: usize) -> String {
    let post = crate::media::identity::post_timestamp(item);
    let post_value = |format: &str| {
        post.map(|date| date.format(format).to_string())
            .unwrap_or_else(|| "unknown".into())
    };
    let asset = crate::media::identity::asset_id(item);
    let rendered = template
        .replace("{post_date}", &post_value("%Y-%m-%d"))
        .replace("{post_time}", &post_value("%H-%M-%S"))
        .replace("{post_datetime}", &post_value("%Y-%m-%d_%H-%M-%S"))
        .replace(
            "{name}",
            if item.author_name.is_empty() {
                &item.username
            } else {
                &item.author_name
            },
        )
        .replace(
            "{media_id}",
            if asset.is_empty() {
                &item.tweet_id
            } else {
                &asset
            },
        )
        .replace("{date}", &current_utc_date())
        .replace("{handle}", item.username.trim_start_matches('@'))
        .replace("{tweet_id}", &item.tweet_id)
        .replace("{index}", &(index + 1).to_string())
        .replace(
            "{type}",
            if item.media_type == "animated_gif" {
                "gif"
            } else {
                &item.media_type
            },
        )
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let base = sanitize_filename(&rendered);
    let base = base
        .trim_matches(['.', ' '])
        .chars()
        .take(120)
        .collect::<String>();
    if base.is_empty() {
        format!("media_{}", index + 1)
    } else if is_windows_reserved_name(&base) {
        format!("_{base}")
    } else {
        base
    }
}

fn is_windows_reserved_name(value: &str) -> bool {
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn filename_preview(template: &str) -> String {
    let sample = MediaCandidate {
        username: "NASA".into(),
        tweet_id: "1989033613824815258".into(),
        created_at: "Fri Jun 20 10:45:56 +0000 2025".into(),
        author_name: "NASA".into(),
        url: "https://pbs.twimg.com/media/Gx1aB2cXkAA7Yz9.jpg".into(),
        media_type: "photo".into(),
        ..MediaCandidate::default()
    };
    format!("{}.jpg", render_filename_stem(template, &sample, 0))
}

pub fn folder_name_preview(template: &str) -> String {
    let sample = MediaCandidate {
        username: "elonmusk".into(),
        author_name: "Elon Musk".into(),
        ..MediaCandidate::default()
    };
    render_folder_name_with_date(template, &sample, "20250620")
}

pub(crate) fn render_folder_name(template: &str, item: &MediaCandidate) -> String {
    let date = current_utc_date().replace('-', "");
    render_folder_name_with_date(template, item, &date)
}

fn render_folder_name_with_date(template: &str, item: &MediaCandidate, date: &str) -> String {
    let template = if template.trim().is_empty() {
        "{handle}"
    } else {
        template
    };
    let handle = item.username.trim().trim_start_matches('@');
    let display_name = if item.author_name.trim().is_empty() {
        handle
    } else {
        item.author_name.trim()
    };
    let rendered = template
        .replace("{handle}", handle)
        .replace("{username}", handle)
        .replace("{name}", display_name)
        .replace("{account_name}", display_name)
        .replace("{date}", date);
    sanitize_folder_component(&rendered, handle)
}

pub(crate) fn sanitize_folder_component(value: &str, fallback: &str) -> String {
    let clean = |value: &str| {
        sanitize_filename(value)
            .trim_matches(['.', ' '])
            .chars()
            .take(120)
            .collect::<String>()
    };
    let name = clean(value);
    let name = if name.is_empty() {
        clean(fallback)
    } else {
        name
    };
    let name = if name.is_empty() {
        "account".to_owned()
    } else {
        name
    };
    if is_windows_reserved_name(&name) {
        format!("_{name}")
    } else {
        name
    }
}

fn current_utc_date() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = (seconds / 86_400) as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn current_date_label() -> String {
    current_utc_date()
}

pub(crate) fn file_extension(item: &MediaCandidate) -> String {
    if item.media_type == "text" {
        return "txt".into();
    }
    if let Ok(url) = reqwest::Url::parse(&item.url) {
        if let Some(format) = url
            .query_pairs()
            .find(|(key, _)| key == "format")
            .map(|(_, value)| value.to_ascii_lowercase())
            && !format.is_empty()
            && format.len() <= 5
            && format.chars().all(char::is_alphanumeric)
        {
            return format;
        }
        if let Some(extension) = Path::new(url.path())
            .extension()
            .and_then(|ext| ext.to_str())
            .filter(|ext| {
                !ext.is_empty() && ext.len() <= 5 && ext.chars().all(char::is_alphanumeric)
            })
        {
            return extension.to_ascii_lowercase();
        }
    }
    match item.media_type.as_str() {
        "video" | "animated_gif" => "mp4".into(),
        _ => "jpg".into(),
    }
}

fn sanitize_filename(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(['_', ' '])
        .to_owned()
}

#[cfg(test)]
mod post_filename_tests {
    use super::*;
    #[test]
    fn post_filename_tokens_preserve_download_date_and_sanitize_names() {
        let item = MediaCandidate {
            created_at: "Sun Aug 31 17:52:02 +0000 2025".into(),
            username: "demo".into(),
            author_name: "A/B:*Artist".into(),
            tweet_id: "123".into(),
            url: "https://pbs.twimg.com/media/ABC.jpg?name=orig".into(),
            ..Default::default()
        };
        assert_eq!(
            render_filename_stem("{post_date}_{post_time}_{media_id}_{name}", &item, 0),
            "2025-08-31_17-52-02_ABC_A_B__Artist"
        );
        assert_eq!(render_filename_stem("{date}", &item, 0), current_utc_date());
        assert_eq!(
            render_filename_stem("{post_datetime}", &MediaCandidate::default(), 0),
            "unknown"
        );
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let first = media_filename(&item, 0, &fixture.0, "{post_date}_{media_id}");
        std::fs::write(fixture.0.join(&first), b"existing").unwrap();
        assert_ne!(
            media_filename(&item, 0, &fixture.0, "{post_date}_{media_id}"),
            first
        );
    }
}
