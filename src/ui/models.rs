//! Turns fetched media and history entries into the rows the UI shows.
use std::rc::Rc;

use crate::ui::runtime::{Image, Model, ModelRc, VecModel};

use crate::AppWindow;
use crate::HistoryItem;
use crate::MediaItem;

use crate::media::images::{self as remote_images, Kind};

use crate::accounts::profile::{account_profile_from_json, format_count, format_preview_date};
use crate::download::engine::{HistoryEntry, format_bytes};
use crate::download::naming::file_extension;
use crate::media::candidates::{
    MediaCandidate, photo_preview_url, selected_media_url, thumbnail_url,
};

pub fn to_history_model(
    entries: &[HistoryEntry],
    query: &str,
    saved_only: bool,
) -> ModelRc<HistoryItem> {
    let rows = if saved_only {
        history_rows(
            entries
                .iter()
                .filter(|entry| entry.download.is_some())
                .map(|entry| (entry, 0, String::new())),
            query,
        )
    } else {
        crate::fetch::sessions::groups(entries)
            .into_iter()
            .flat_map(|group| {
                let mut rows = history_rows(
                    std::iter::once((
                        group.sessions[0],
                        group.sessions.len().min(i32::MAX as usize) as i32,
                        crate::fetch::sessions::label(group.sessions[0]),
                    )),
                    query,
                );
                for row in &mut rows {
                    row.media_count = crate::fetch::archives::media_count(&group.sessions)
                        .min(i32::MAX as usize) as i32;
                }
                rows
            })
            .collect()
    };
    model_from_history_rows(rows)
}

pub fn model_from_history_rows(rows: Vec<HistoryItem>) -> ModelRc<HistoryItem> {
    Rc::new(VecModel::from(rows)).into()
}
pub fn history_rows<'a>(
    entries: impl IntoIterator<Item = (&'a HistoryEntry, i32, String)>,
    query: &str,
) -> Vec<HistoryItem> {
    let query = query.trim().to_lowercase();
    entries
        .into_iter()
        .filter_map(|(entry, session_count, group_label)| {
            let saved_count = entry.saved_count();
            let title = if entry.account_name.is_empty() {
                format!("@{}", entry.username)
            } else {
                entry.account_name.clone()
            };
            let subtitle = format!(
                "{} · {} posts · {} media",
                entry.fetched_at,
                entry.tweet_count,
                entry.media_count()
            );
            let searchable = format!(
                "{} {} {} @{} {}",
                title, subtitle, entry.source_url, entry.username, entry.id
            )
            .to_lowercase();
            if !query.is_empty() && !searchable.contains(&query) {
                return None;
            }
            let profile = account_profile_from_json(&entry.json);
            let avatar_image = profile.avatar_image.clone();
            let has_avatar = avatar_image.size().width > 0;
            let (age_key, age_count) = history_age(entry);
            Some(HistoryItem {
                update_eligible: crate::history::refresh::profile(entry).is_some(),
                account_labels: "".into(),
                account_color: Default::default(),
                session_count,
                group_label,
                id: entry.id.clone(),
                title,
                subtitle,
                source_url: entry.source_url.clone(),
                media_count: entry.media_count().min(i32::MAX as usize) as i32,
                saved_count: saved_count.min(i32::MAX as usize) as i32,
                handle: entry.username.clone(),
                avatar_image,
                avatar_url: profile.avatar_url,
                avatar_square: profile.avatar_square,
                has_avatar,
                age_key,
                age_count,
                fetched_at: entry.fetched_at.clone(),
                output_dir: entry
                    .download
                    .as_ref()
                    .map(|record| record.output_dir.clone())
                    .unwrap_or_default(),
                size_text: entry
                    .download
                    .as_ref()
                    .map(|record| format_bytes(record.total_bytes))
                    .unwrap_or_default(),
                earlier_download: entry.download.as_ref().is_some_and(|record| record.earlier),
            })
        })
        .collect::<Vec<_>>()
}

fn history_age(entry: &HistoryEntry) -> (String, i32) {
    if entry.download.as_ref().is_some_and(|record| record.earlier) {
        return (String::new(), 0);
    }
    let Some(timestamp) = entry
        .id
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 1_000_000_000_000)
    else {
        return (String::new(), 0);
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let elapsed = now.saturating_sub(timestamp / 1000);
    let (key, count) = if elapsed < 60 {
        ("Just now", 0)
    } else if elapsed < 3600 {
        ("{} minutes ago", elapsed / 60)
    } else if elapsed < 86400 {
        ("{} hours ago", elapsed / 3600)
    } else {
        ("{} days ago", elapsed / 86400)
    };
    (key.to_owned(), count.min(i32::MAX as u64) as i32)
}

pub fn to_ui_model(candidates: &[MediaCandidate]) -> ModelRc<MediaItem> {
    model_from_rows(to_ui_rows(candidates))
}

pub fn to_ui_rows(candidates: &[MediaCandidate]) -> Vec<MediaItem> {
    candidates
        .iter()
        .map(|item| {
            let dimensions = media_dimensions(item);
            let engagement = format!(
                "{} replies · {} reposts · {} likes · {} views",
                item.replies, item.retweets, item.likes, item.views
            );
            let thumbnail_url = thumbnail_url(item);
            let preview_url = if item.media_type == "photo" {
                photo_preview_url(item)
            } else {
                item.preview_url.clone()
            };
            let preview_image = remote_images::image(Kind::Thumbnail, &thumbnail_url);
            let detail_image = if item.media_type == "photo" {
                remote_images::image(Kind::Preview, &preview_url)
            } else {
                Image::default()
            };
            let missing_saved_file =
                item.status == "Saved" && !crate::download::saved_files::exists(item);
            MediaItem {
                author_name: if item.author_name.is_empty() {
                    item.username.clone()
                } else {
                    item.author_name.clone()
                },
                author_handle: item.username.clone(),
                author_verified: item.author_verified,
                author_avatar_url: item.author_avatar_url.clone(),
                author_avatar_square: item.author_avatar_square,
                author_avatar_image: remote_images::image(
                    remote_images::avatar_kind(item.author_avatar_square),
                    &item.author_avatar_url,
                ),
                replies: format_count(item.replies),
                reposts: format_count(item.retweets),
                likes: format_count(item.likes),
                views: format_count(item.views),
                quotes: format_count(item.quotes),
                bookmarks: format_count(item.bookmarks),
                alt_text: item.alt_text.clone(),
                is_repost: item.is_repost,
                is_reply: item.is_reply,
                is_quote: item.is_quote,
                reposted_by: item.reposted_by.clone(),
                preview_date: format_preview_date(&item.created_at),
                file_extension: file_extension(item).to_uppercase(),
                title: if item.author_name.is_empty() {
                    format!("@{} · {}", item.username, item.media_type)
                } else {
                    format!(
                        "{} · @{} · {}",
                        item.author_name, item.username, item.media_type
                    )
                },
                detail: format!("{} · {}", item.created_at, item.tweet_id),
                media_type: item.media_type.clone(),
                status: if missing_saved_file {
                    "Ready".into()
                } else {
                    item.status.clone()
                },
                url: item.url.clone(),
                tweet_url: item.tweet_url.clone(),
                preview_url,
                playback_url: if matches!(item.media_type.as_str(), "video" | "animated_gif") {
                    selected_media_url(item, "highest", "orig")
                } else {
                    String::new()
                },
                thumbnail_url,
                preview_image,
                detail_image,
                tweet_text: item.tweet_text.clone(),
                created_at: item.created_at.clone(),
                source: item.source.clone(),
                dimensions,
                engagement,
                saved_path: if missing_saved_file {
                    "".into()
                } else {
                    item.saved_path.clone()
                },
                media_index: item.media_index.min(i32::MAX as usize) as i32,
                is_new: item.is_new,
                payload_pending: false,
                sort_key: crate::media::identity::post_timestamp(item)
                    .map(|date| date.format("%Y-%m-%dT%H:%M:%S%.3f").to_string())
                    .unwrap_or_default(),
            }
        })
        .collect::<Vec<_>>()
}

pub fn model_from_rows(rows: Vec<MediaItem>) -> ModelRc<MediaItem> {
    Rc::new(VecModel::from(rows)).into()
}

/// Apply status changes to the shown results without replacing the model.
/// Replacing it rebuilds every card, its cached layer and thumbnails; when the
/// same media are shown in the same order, only rows that changed are written.
pub fn refresh_ui_model(app: &AppWindow, candidates: &[MediaCandidate]) {
    let current = app.get_media_items();
    if let Some(model) = current
        .as_any()
        .downcast_ref::<crate::history::paged::PagedModel>()
    {
        model.apply_candidates(candidates);
        crate::media::results::refresh_selection_state(app);
        return;
    }
    let rows = to_ui_rows(candidates);
    let Some(rows) = (match current.as_any().downcast_ref::<VecModel<MediaItem>>() {
        Some(model) => update_rows_in_place(model, rows),
        None => Some(rows),
    }) else {
        // Labels such as "Select filter" depend on statuses but do not track rows.
        crate::media::results::refresh_selection_state(app);
        return;
    };
    app.set_media_items(model_from_rows(rows));
}

/// Writes changed rows into `model` when it holds the same media in the same
/// order. Otherwise returns `rows` so the caller can install a new model.
pub(crate) fn update_rows_in_place(
    model: &impl Model<Data = MediaItem>,
    rows: Vec<MediaItem>,
) -> Option<Vec<MediaItem>> {
    if model.row_count() != rows.len()
        || !model
            .iter()
            .zip(&rows)
            .all(|(shown, row)| shown.media_index == row.media_index)
    {
        return Some(rows);
    }
    for (index, row) in rows.into_iter().enumerate() {
        replace_row(model, index, row);
    }
    None
}

/// Shows only the `changed` media, matched by media index; every other row is
/// kept as it is. Media that is not shown is skipped.
pub fn patch_ui_rows(app: &AppWindow, changed: &[MediaCandidate]) {
    let current = app.get_media_items();
    if let Some(model) = current
        .as_any()
        .downcast_ref::<crate::history::paged::PagedModel>()
    {
        model.apply_candidates(changed);
    } else if let Some(model) = current.as_any().downcast_ref::<VecModel<MediaItem>>() {
        patch_rows(model, to_ui_rows(changed));
    }
    crate::media::results::refresh_selection_state(app);
}

pub(crate) fn patch_rows(model: &impl Model<Data = MediaItem>, rows: Vec<MediaItem>) {
    for row in rows {
        // Rows are usually in media order, so try the row at that position first.
        let hint = usize::try_from(row.media_index).ok();
        let index = hint
            .filter(|&index| {
                model
                    .row_data(index)
                    .is_some_and(|shown| shown.media_index == row.media_index)
            })
            .or_else(|| {
                model
                    .iter()
                    .position(|shown| shown.media_index == row.media_index)
            });
        if let Some(index) = index {
            replace_row(model, index, row);
        }
    }
}

/// Writes `row` at `index` if it changed, keeping images already decoded there.
fn replace_row(model: &impl Model<Data = MediaItem>, index: usize, mut row: MediaItem) {
    let shown = model.row_data(index).unwrap();
    if row.preview_image.size().width == 0 {
        row.preview_image = shown.preview_image.clone();
    }
    if row.detail_image.size().width == 0 {
        row.detail_image = shown.detail_image.clone();
    }
    if row.author_avatar_image.size().width == 0
        && row.author_avatar_url == shown.author_avatar_url
        && row.author_avatar_square == shown.author_avatar_square
    {
        row.author_avatar_image = shown.author_avatar_image.clone();
    }
    if !same_row(&row, &shown) {
        model.set_row_data(index, row);
    }
}

fn same_row(row: &MediaItem, shown: &MediaItem) -> bool {
    row == shown
}

fn media_dimensions(item: &MediaCandidate) -> String {
    let size = if item.width > 0 && item.height > 0 {
        format!("{} × {}", item.width, item.height)
    } else {
        String::new()
    };
    if item.duration_ms > 0 {
        let seconds = item.duration_ms as f64 / 1000.0;
        if size.is_empty() {
            format!("{seconds:.1}s")
        } else {
            format!("{size} · {seconds:.1}s")
        }
    } else {
        size
    }
}

#[cfg(test)]
mod ui_model_refresh_tests {
    use super::*;
    use std::cell::RefCell;

    /// Records which rows were written, so the test can assert on targeted updates.
    struct Recording {
        rows: VecModel<MediaItem>,
        written: RefCell<Vec<usize>>,
    }
    impl Model for Recording {
        type Data = MediaItem;
        fn row_count(&self) -> usize {
            self.rows.row_count()
        }
        fn row_data(&self, row: usize) -> Option<MediaItem> {
            self.rows.row_data(row)
        }
        fn set_row_data(&self, row: usize, data: MediaItem) {
            self.written.borrow_mut().push(row);
            self.rows.set_row_data(row, data);
        }
    }

    fn row(index: i32, status: &str) -> MediaItem {
        MediaItem {
            media_index: index,
            status: status.into(),
            ..Default::default()
        }
    }

    #[test]
    fn status_refresh_updates_only_changed_rows_and_keeps_decoded_images() {
        let thumbnail = Image::from_rgba8(crate::ui::runtime::SharedPixelBuffer::new(4, 3));
        let mut first = row(0, "Ready");
        first.preview_image = thumbnail.clone();
        let model = Recording {
            rows: VecModel::from(vec![first, row(1, "Ready"), row(2, "Ready")]),
            written: RefCell::default(),
        };

        let rest = update_rows_in_place(
            &model,
            vec![row(0, "Saved"), row(1, "Ready"), row(2, "Failed")],
        );

        assert!(rest.is_none());
        assert_eq!(*model.written.borrow(), vec![0, 2]);
        assert_eq!(model.row_data(0).unwrap().status, "Saved");
        assert_eq!(model.row_data(0).unwrap().preview_image.size().width, 4);
        assert_eq!(model.row_data(2).unwrap().status, "Failed");
    }

    #[test]
    fn different_media_or_order_asks_for_a_new_model() {
        let model = VecModel::from(vec![row(0, "Ready"), row(1, "Ready")]);
        assert!(update_rows_in_place(&model, vec![row(1, "Ready"), row(0, "Ready")]).is_some());
        assert!(update_rows_in_place(&model, vec![row(0, "Ready")]).is_some());
        assert_eq!(model.row_data(0).unwrap().media_index, 0);
    }

    #[test]
    fn patches_write_only_the_changed_media_wherever_it_is_shown() {
        let thumbnail = Image::from_rgba8(crate::ui::runtime::SharedPixelBuffer::new(4, 3));
        let mut sorted = row(5, "Ready");
        sorted.preview_image = thumbnail.clone();
        // Row 1 holds media 5: the rows are not in media order.
        let model = Recording {
            rows: VecModel::from(vec![row(0, "Ready"), sorted, row(2, "Ready")]),
            written: RefCell::default(),
        };

        patch_rows(
            &model,
            vec![
                row(2, "Saved"),
                row(5, "Failed"),
                row(9, "Saved"),
                row(0, "Ready"),
            ],
        );

        assert_eq!(
            *model.written.borrow(),
            vec![2, 1],
            "unchanged and unknown media are skipped"
        );
        assert_eq!(model.row_data(2).unwrap().status, "Saved");
        assert_eq!(model.row_data(1).unwrap().status, "Failed");
        assert_eq!(model.row_data(1).unwrap().preview_image.size().width, 4);
        assert_eq!(model.row_count(), 3);
    }
}
