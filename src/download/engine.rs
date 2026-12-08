use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, time::sleep};

use crate::download::progress::{Event, Progress};

use crate::platform::paths as data_paths;

use crate::accounts::profile::{
    account_profile_username, account_string, profile_image_url, publish_account_preview,
};
use crate::download::naming::{
    current_date_label, file_extension, media_filename, part_file, render_folder_name,
    sanitize_folder_component,
};
use crate::media::candidates::{MediaCandidate, collect_media, selected_media_url};
// Used by the tests below through `use super::*`.
#[cfg(test)]
use crate::{
    accounts::profile::original_profile_image_url,
    config::AppSettings,
    media::candidates::{
        ImageVariant, detail_preview_url, fallback_thumbnail_url, image_url_with_size,
        photo_preview_url, thumb_url, thumbnail_url,
    },
    ui::models::to_ui_rows,
};

pub const POSTS_PER_REQUEST: usize = 100;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    pub id: String,
    pub fetched_at: String,
    pub source_url: String,
    pub account_name: String,
    pub username: String,
    pub tweet_count: usize,
    pub media: Vec<MediaCandidate>,
    pub json: String,
    pub profile: Option<ExtractionProfile>,
    pub next_cursor: String,
    pub has_more: bool,
    pub download: Option<DownloadRecord>,
    #[serde(skip)]
    pub stored: Option<crate::history::storage::StoredEntry>,
}

impl HistoryEntry {
    pub fn media_count(&self) -> usize {
        self.stored
            .as_ref()
            .map_or(self.media.len(), |stored| stored.summary.count)
    }
    pub fn saved_count(&self) -> usize {
        self.stored.as_ref().map_or_else(
            || {
                self.media
                    .iter()
                    .filter(|item| crate::download::saved_files::exists(item))
                    .count()
            },
            |stored| stored.summary.saved,
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadRecord {
    pub output_dir: String,
    pub total_bytes: u64,
    pub media_filter: String,
    pub earlier: bool,
}

#[derive(Clone, Default)]
pub struct BackendState {
    pub candidates: Vec<MediaCandidate>,
    pub json: String,
    pub profile: Option<ExtractionProfile>,
    pub next_cursor: String,
    pub has_more: bool,
    pub tweet_count: usize,
    pub history_id: String,
    pub fetch_json: Option<String>,
    pub stored_view: Option<std::sync::Arc<crate::history::paged::StoredView>>,
    pub prepared_download: bool,
}

impl BackendState {
    pub fn pagination_json(&self) -> String {
        self.fetch_json.clone().unwrap_or_else(|| self.json.clone())
    }
}

#[derive(Clone, Debug, Default)]
pub struct ExtractionOptions {
    pub url: String,
    pub media_timeline: bool,
    pub media_reposts: bool,
    pub auth_token: String,
    pub max_posts: usize,
    pub page_size: usize,
    pub media_type: String,
    pub retweets: String,
    pub no_videos: bool,
    pub text_tweets: bool,
    pub cursor: String,
    pub previous_json: Option<String>,
    pub refresh_boundary: HashSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtractionProfile {
    pub media_timeline: bool,
    pub media_reposts: bool,
    pub input_url: String,
    pub date_filter_enabled: bool,
    pub start_date: String,
    pub end_date: String,
    pub url: String,
    pub page_size: usize,
    pub media_type: String,
    pub retweets: String,
    pub no_videos: bool,
    pub text_tweets: bool,
}

impl From<&ExtractionOptions> for ExtractionProfile {
    fn from(options: &ExtractionOptions) -> Self {
        Self {
            url: options.url.clone(),
            media_timeline: options.media_timeline,
            media_reposts: options.media_reposts,
            page_size: options.page_size,
            media_type: options.media_type.clone(),
            retweets: options.retweets.clone(),
            no_videos: options.no_videos,
            text_tweets: options.text_tweets,
            ..Default::default()
        }
    }
}

pub struct ExtractionOutcome {
    pub candidates: Vec<MediaCandidate>,
    pub json: String,
    pub tweet_count: usize,
    pub pages: usize,
    pub warning: Option<String>,
    pub next_cursor: String,
    pub has_more: bool,
    pub account_name: String,
    pub username: String,
}

pub struct DownloadSummary {
    pub message: String,
    pub progress: f32,
}

pub fn app_data_dir() -> Option<PathBuf> {
    data_paths::app_data_dir()
}

pub fn history_entry_from_response(json: String) -> Option<HistoryEntry> {
    let value: Value = serde_json::from_str(&json).ok()?;
    value.get("tweets")?.as_array()?;
    let username = account_profile_username(&json);
    if username.is_empty() {
        return None;
    }
    let account_name = account_string(value.get("account").unwrap_or(&Value::Null), &["name"]);
    let media = collect_media(&value);
    Some(HistoryEntry {
        id: new_history_id(),
        fetched_at: current_date_label(),
        source_url: format!("https://x.com/{username}"),
        username,
        account_name,
        tweet_count: value.get("tweets")?.as_array()?.len(),
        media,
        json,
        ..Default::default()
    })
}

pub async fn extract(
    options: ExtractionOptions,
    reporter: Progress,
    cancel: Arc<AtomicBool>,
    extraction_generation: i32,
    publish_results: bool,
) -> Result<ExtractionOutcome, String> {
    let is_continuation = options.previous_json.is_some();
    let previous_response = options
        .previous_json
        .as_deref()
        .map(serde_json::from_str::<Value>)
        .transpose()
        .map_err(|error| format!("Could not read the previous fetch response: {error}"))?
        .unwrap_or(Value::Null);
    let mut cursor = options.cursor.clone();
    let mut seen_cursors = HashSet::new();
    if !cursor.is_empty() {
        seen_cursors.insert(cursor.clone());
    }
    let mut tweets = previous_response
        .get("tweets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut seen_ids = tweets
        .iter()
        .filter_map(|tweet| {
            tweet
                .get("tweet_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect::<HashSet<_>>();
    let mut account = previous_response
        .get("account")
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    let mut rate_limit = previous_response
        .get("rate_limit")
        .cloned()
        .unwrap_or(Value::Null);
    let mut candidates = collect_media(&json!({
        "account": account.clone(),
        "tweets": tweets.clone(),
    }));
    candidates.retain(|item| eligible_candidate(item, &options));
    for (index, item) in candidates.iter_mut().enumerate() {
        item.media_index = index;
    }
    let mut seen_media_urls = candidates
        .iter()
        .map(|candidate| candidate.url.clone())
        .collect::<HashSet<_>>();
    // A rate-limited page may switch tokens; later pages keep the one that worked.
    let mut token = options.auth_token.clone();
    let mut page_policy = crate::fetch::policy::Pages::default();
    let mut pages = 0usize;
    let mut preview_account = None;
    let mut warning = None;
    let mut response_has_more = previous_response
        .get("has_more")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    while tweets.len() < options.max_posts {
        if cancel.load(Ordering::Relaxed) {
            warning = Some(format!("Extraction cancelled after {pages} page(s)."));
            break;
        }

        let remaining = options.max_posts.saturating_sub(tweets.len());
        let count = options.page_size.min(remaining).clamp(1, 100);
        let page_number = pages + 1;
        reporter.status(
            format!("Fetching page {page_number}…"),
            if pages == 0 {
                0.0
            } else {
                (tweets.len() as f32 / options.max_posts as f32 * 95.0).min(95.0)
            },
        );

        let page_result = crate::fetch::retry::page(
            reporter.window(),
            cancel.clone(),
            &mut token,
            true,
            |token| {
                let options = ExtractionOptions {
                    auth_token: token,
                    ..options.clone()
                };
                let (cursor, cancel) = (&cursor, cancel.clone());
                async move { fetch_page(&options, count, cursor, cancel).await }
            },
        )
        .await;

        let page = match page_result {
            Ok(page) => page,
            Err(error) if pages > 0 => {
                warning = Some(if cancel.load(Ordering::Relaxed) {
                    format!("Extraction cancelled after {pages} page(s).")
                } else {
                    format!("Stopped after {pages} page(s): {error}")
                });
                break;
            }
            Err(error) => return Err(error.to_string()),
        };

        pages += 1;
        if let Some(value) = page.get("account")
            && value.as_object().is_some_and(|account| !account.is_empty())
        {
            account = value.clone();
        }
        if let Some(value) = page.get("rate_limit")
            && !value.is_null()
        {
            rate_limit = value.clone();
        }

        let page_tweets = page
            .get("tweets")
            .and_then(Value::as_array)
            .ok_or_else(|| "X returned a page without a tweets list.".to_owned())?;
        publish_account_preview(
            reporter.window(),
            extraction_generation,
            publish_results,
            &account,
            page_tweets,
            &mut preview_account,
        );
        let mut new_tweets = Vec::new();
        for tweet in page_tweets {
            let id = tweet
                .get("tweet_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if id.is_empty() || !seen_ids.insert(id) {
                continue;
            }
            if tweets.len() < options.max_posts {
                tweets.push(tweet.clone());
                new_tweets.push(tweet.clone());
            }
        }
        let new_tweet_count = new_tweets.len();
        let page_candidates = collect_media(&json!({
            "account": account.clone(),
            "tweets": new_tweets,
        }));
        for mut candidate in page_candidates {
            if !eligible_candidate(&candidate, &options) {
                continue;
            }
            if seen_media_urls.insert(candidate.url.clone()) {
                candidate.media_index = candidates.len();
                candidates.push(candidate);
            }
        }
        let next = page
            .get("next_cursor")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        response_has_more = page
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && !next.is_empty();

        if !response_has_more {
            break;
        }
        if !seen_cursors.insert(next.clone()) {
            warning = Some("Pagination stopped because X returned a repeated cursor.".into());
            response_has_more = false;
            break;
        }
        if page_policy.overlap(page_tweets, &options.refresh_boundary) {
            response_has_more = false;
            break;
        }
        if page_policy.empty_limit(new_tweet_count) && !options.media_reposts {
            warning = Some(
                "Stopped after five empty pages. Continue is available from the saved cursor."
                    .into(),
            );
            cursor = next;
            break;
        }
        if tweets.len() >= options.max_posts {
            cursor = next;
            break;
        }
        if !is_continuation {
            reporter.report(Event::FetchedPage {
                generation: extraction_generation,
                media: publish_results.then(|| candidates.clone()),
                media_count: candidates.len().min(i32::MAX as usize) as i32,
                has_more: response_has_more && !next.is_empty(),
            });
        }
        cursor = next;
    }

    let has_more = response_has_more && !cursor.is_empty();
    let next_cursor = if has_more { cursor } else { String::new() };
    let mut response = json!({
        "account": account,
        "tweets": tweets,
        "has_more": has_more,
        "fetch_complete": !has_more && warning.is_none(),
    });
    if has_more {
        response["next_cursor"] = Value::String(next_cursor.clone());
    }
    if !rate_limit.is_null() {
        response["rate_limit"] = rate_limit;
    }

    let tweet_count = response["tweets"].as_array().map_or(0, Vec::len);
    let account_name = response
        .get("account")
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let username = response
        .get("account")
        .and_then(|value| value.get("username"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let json = serde_json::to_string_pretty(&response)
        .map_err(|error| format!("Could not encode the combined fetch output: {error}"))?;

    Ok(ExtractionOutcome {
        candidates,
        json,
        tweet_count,
        pages,
        warning,
        next_cursor,
        has_more,
        account_name,
        username,
    })
}

/// Fetches one timeline page for `options` through the shared extractor.
pub(crate) async fn fetch_page(
    options: &ExtractionOptions,
    count: usize,
    cursor: &str,
    cancel: Arc<AtomicBool>,
) -> Result<Value, crate::fetch::error::FetchError> {
    let route = crate::fetch::strategy::request(
        &options.url,
        options.media_timeline,
        options.media_reposts,
        &options.retweets,
        cursor,
    )?;
    crate::extractor::pool::request(options, &route, count, cancel)
        .await
        .map(|page| crate::fetch::strategy::finish(page, &route))
}

fn eligible_candidate(item: &MediaCandidate, options: &ExtractionOptions) -> bool {
    if item.media_type == "text" {
        options.text_tweets
    } else {
        crate::media::results::matches_kind(&item.media_type, &options.media_type)
            && !(options.no_videos && item.media_type == "video")
    }
}

fn metadata_eligible(item: &MediaCandidate, convert_gif: bool) -> bool {
    !(convert_gif && item.media_type == "animated_gif")
        && crate::download::metadata::EXTENSIONS.contains(&file_extension(item).as_str())
}

/// Where and how downloaded media is saved: the user's download settings.
#[derive(Clone, Default)]
pub struct SaveOptions {
    pub output_dir: PathBuf,
    pub filename_format: String,
    pub folder_name_format: String,
    /// Used instead of the folder name rendered from `folder_name_format`.
    pub folder_name_override: Option<String>,
    pub video_quality: String,
    pub image_size: String,
    pub concurrent_downloads: usize,
    pub retry_attempts: usize,
    pub convert_gif: bool,
    pub gif_options: crate::download::gifs::Options,
    pub policy: crate::download::policy::Options,
}

/// What every file of one download shares.
#[derive(Clone)]
struct Shared {
    client: reqwest::Client,
    throttle: Arc<crate::download::policy::Throttle>,
    reporter: Progress,
    cancel: Arc<AtomicBool>,
}

/// Saves an account's profile image or banner. Uses the output folder, folder
/// name format, retry attempts and policy of `save`.
pub async fn download_profile_image(
    json: String,
    kind: String,
    size: String,
    save: SaveOptions,
    reporter: Progress,
    cancel: Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let SaveOptions {
        output_dir: output,
        folder_name_format: folder_format,
        retry_attempts,
        policy,
        ..
    } = save;
    let url = profile_image_url(&json, &kind, &size)
        .ok_or("This account has no downloadable profile image.")?;
    let username = account_profile_username(&json);
    let value: Value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    let candidate = MediaCandidate {
        url,
        username,
        author_name: account_string(value.get("account").unwrap_or(&Value::Null), &["name"]),
        media_type: kind,
        ..Default::default()
    };
    let directory = output.join(render_folder_name(&folder_format, &candidate));
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| error.to_string())?;
    let throttle = crate::download::policy::Throttle::new(policy);
    let client = crate::network::proxy::builder()
        .user_agent("Mozilla/5.0 TwitterXMediaBatchDownloader/1.0")
        .connect_timeout(crate::network::timeouts::connect())
        .build()
        .map_err(|error| error.to_string())?;
    let shared = Shared {
        client,
        throttle,
        reporter,
        cancel,
    };
    download_one_with_policy(
        &shared,
        &candidate,
        &directory,
        0,
        "{handle}_{type}",
        None,
        retry_attempts,
    )
    .await
    .map_err(|error| match error {
        DownloadError::Cancelled => "Download cancelled.".into(),
        DownloadError::Failed(message) | DownloadError::Transient(message, _) => message,
    })
}

/// Downloads the media `media_filter` selects ("selected" uses
/// `selected_indices`), skipping files that are already saved.
pub async fn download_all(
    mut candidates: Vec<MediaCandidate>,
    media_filter: &str,
    selected_indices: Vec<usize>,
    save: SaveOptions,
    backend: Arc<Mutex<BackendState>>,
    reporter: Progress,
    cancel: Arc<AtomicBool>,
) -> DownloadSummary {
    let SaveOptions {
        output_dir,
        filename_format,
        folder_name_format,
        folder_name_override,
        video_quality,
        image_size,
        concurrent_downloads,
        retry_attempts,
        convert_gif,
        gif_options,
        policy,
    } = save;
    crate::download::saved_files::reconcile(&mut candidates);
    backend
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .candidates = candidates.clone();
    if let Err(error) = tokio::fs::create_dir_all(&output_dir).await {
        return DownloadSummary {
            message: format!("Could not create output folder: {error}"),
            progress: 0.0,
        };
    }
    let throttle = crate::download::policy::Throttle::new(policy);
    let client = match crate::network::proxy::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) TwitterXMediaBatchDownloader/1.0")
        .connect_timeout(crate::network::timeouts::connect())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return DownloadSummary {
                message: format!("Could not initialize the downloader: {error}"),
                progress: 0.0,
            };
        }
    };

    let paged = backend.lock().unwrap().stored_view.is_some();
    let selected = selected_indices.into_iter().collect::<HashSet<_>>();
    let pending = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            (matches_download_scope(index, item, media_filter, &selected)
                && !crate::download::saved_files::exists(item))
            .then_some(index)
        })
        .collect::<Vec<_>>();
    let total = pending.len();
    if total == 0 {
        return DownloadSummary {
            message: "All selected media files are already saved.".into(),
            progress: 100.0,
        };
    }
    if convert_gif
        && pending
            .iter()
            .any(|index| candidates[*index].media_type == "animated_gif")
        && let Err(error) =
            crate::updates::ffmpeg::ensure_available(reporter.window(), cancel.clone(), true).await
    {
        return DownloadSummary {
            message: format!("Could not prepare FFmpeg: {error}"),
            progress: 0.0,
        };
    }
    let metadata_tool = if policy.embed_metadata
        && pending
            .iter()
            .any(|index| metadata_eligible(&candidates[*index], convert_gif))
    {
        match crate::download::metadata::ensure_available(reporter.window(), cancel.clone()).await {
            Ok(path) => Some(path),
            Err(error) => {
                return DownloadSummary {
                    message: format!("Could not prepare ExifTool: {error}"),
                    progress: 0.0,
                };
            }
        }
    } else {
        None
    };
    let metadata_errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let metrics = Arc::new(Mutex::new(BatchMetrics {
        transfers: vec![TransferAmount::default(); total],
        ..Default::default()
    }));
    let workers = crate::download::policy::worker_count(
        concurrent_downloads,
        pending
            .iter()
            .map(|index| candidates[*index].media_type.as_str()),
    );
    let shared = Shared {
        client,
        throttle,
        reporter: reporter.clone(),
        cancel: cancel.clone(),
    };
    let jobs = pending
        .into_iter()
        .enumerate()
        .map(|(slot, index)| {
            let candidate = candidates[index].clone();
            let shared = shared.clone();
            let cancel = cancel.clone();
            let transfer = TransferSlot {
                metrics: metrics.clone(),
                slot,
            };
            let folder_name = folder_name_override
                .as_deref()
                .map(|name| sanitize_folder_component(name, &candidate.username))
                .unwrap_or_else(|| render_folder_name(&folder_name_format, &candidate));
            let mut item_output_dir = output_dir.join(folder_name);
            if policy.separate_types {
                item_output_dir = item_output_dir
                    .join(crate::download::policy::media_folder(&candidate.media_type));
            }
            let mut download_item = candidate.clone();
            download_item.url = selected_media_url(&candidate, &video_quality, &image_size);
            let template = filename_format.clone();
            let metadata_tool = metadata_tool.clone();
            let metadata_errors = metadata_errors.clone();
            async move {
                let result = async {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(DownloadError::Cancelled);
                    }
                    if convert_gif && download_item.media_type == "animated_gif" {
                        crate::download::gifs::executable().map_err(DownloadError::Failed)?;
                    }
                    tokio::fs::create_dir_all(&item_output_dir)
                        .await
                        .map_err(|error| DownloadError::Failed(error.to_string()))?;
                    let path = download_one_with_policy(
                        &shared,
                        &download_item,
                        &item_output_dir,
                        download_item.media_index,
                        &template,
                        Some(transfer),
                        retry_attempts,
                    )
                    .await?;
                    if convert_gif && download_item.media_type == "animated_gif" {
                        crate::download::gifs::convert_download(&path, gif_options, cancel.clone())
                            .await
                            .map_err(|error| {
                                if cancel.load(Ordering::Relaxed) {
                                    DownloadError::Cancelled
                                } else {
                                    DownloadError::Failed(error)
                                }
                            })
                    } else {
                        if let Some(error) = crate::download::metadata::tag_download(
                            metadata_tool.as_deref(),
                            &path,
                            &candidate,
                            cancel.clone(),
                        )
                        .await
                        {
                            metadata_errors.lock().unwrap().push(error);
                        }
                        Ok(path)
                    }
                }
                .await;
                let result = match result {
                    Ok(path) => {
                        let signature =
                            crate::download::integrity::signature(path.clone(), cancel.clone())
                                .await;
                        Ok((path, signature))
                    }
                    Err(error) => Err(error),
                };
                (index, result)
            }
        })
        .collect::<Vec<_>>();
    let mut downloads = futures_util::stream::iter(jobs).buffer_unordered(workers);
    let mut success = 0usize;
    let mut failed = 0usize;
    let mut cancelled = false;
    let mut finished = 0;
    let mut processed = 0;
    let mut row_updates = Vec::new();
    while let Some((index, result)) = downloads.next().await {
        match result {
            Ok((path, signature)) => {
                success += 1;
                candidates[index].status = "Saved".into();
                candidates[index].integrity_error.clear();
                candidates[index].saved_path = path.to_string_lossy().into_owned();
                if let Some(signature) = signature {
                    signature.apply(&mut candidates[index]);
                }
            }
            Err(DownloadError::Cancelled) => {
                candidates[index].status = "Cancelled".into();
                cancelled = true;
            }
            Err(DownloadError::Failed(error) | DownloadError::Transient(error, _)) => {
                failed += 1;
                candidates[index].status = "Failed".into();
                crate::platform::logging::error(format!("Download failed: {error}"));
            }
        }
        finished += 1;
        let detail = {
            let mut metrics = metrics.lock().unwrap_or_else(|error| error.into_inner());
            metrics.saved = success;
            metrics.failed = failed;
            metrics.detail()
        };
        if candidates[index].status != "Cancelled" {
            processed += 1;
        }
        let progress = processed as f32 / total as f32 * 100.0;
        {
            let mut state = backend.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(current) = state
                .candidates
                .iter_mut()
                .find(|item| item.media_index == candidates[index].media_index)
            {
                current.status = candidates[index].status.clone();
                current.saved_path = candidates[index].saved_path.clone();
                current.saved_bytes = candidates[index].saved_bytes;
                current
                    .saved_sha256
                    .clone_from(&candidates[index].saved_sha256);
            }
        }
        reporter.status("Downloading media…", progress);
        reporter.detail(detail);
        row_updates.push(candidates[index].clone());
        if finished % 8 == 0 || finished == total {
            reporter.report(Event::ChangedRows(std::mem::take(&mut row_updates)));
        }
    }
    let progress = if cancelled {
        processed as f32 / total.max(1) as f32 * 100.0
    } else {
        100.0
    };
    {
        let mut state = backend.lock().unwrap_or_else(|e| e.into_inner());
        state.candidates = candidates.clone();
    }
    if paged {
        reporter.report(Event::ChangedRows(row_updates));
    } else {
        // One full refresh at the end also shows rows whose saved file went
        // missing before the download started.
        reporter.report(Event::Rows(candidates.clone()));
    }
    reporter.report(Event::Progress(progress));
    let message = if cancelled {
        format!("Download cancelled · {success} of {total} files saved.")
    } else if failed == 0 {
        format!(
            "Downloaded {success} media files to {}.",
            output_dir.display()
        )
    } else {
        format!("Downloaded {success} of {total} files · {failed} failed.")
    };
    let errors = metadata_errors.lock().unwrap();
    let message = if errors.is_empty() {
        message
    } else {
        format!(
            "{message} Metadata failed for {} file(s): {}",
            errors.len(),
            errors[0]
        )
    };
    DownloadSummary { message, progress }
}

/// Downloads one media item. Returns its path and any metadata warning.
pub async fn download_selected_file(
    item: MediaCandidate,
    save: SaveOptions,
    reporter: Progress,
    cancel: Arc<AtomicBool>,
) -> Result<(PathBuf, Option<String>), String> {
    let SaveOptions {
        output_dir,
        filename_format,
        folder_name_format,
        folder_name_override,
        video_quality,
        image_size,
        retry_attempts,
        convert_gif,
        gif_options,
        policy,
        ..
    } = save;
    let folder_name = folder_name_override
        .as_deref()
        .map(|name| sanitize_folder_component(name, &item.username))
        .unwrap_or_else(|| render_folder_name(&folder_name_format, &item));
    let mut output_dir = output_dir.join(folder_name);
    if policy.separate_types {
        output_dir = output_dir.join(crate::download::policy::media_folder(&item.media_type));
    }
    tokio::fs::create_dir_all(&output_dir)
        .await
        .map_err(|error| format!("Could not create output folder: {error}"))?;
    let throttle = crate::download::policy::Throttle::new(policy);
    let client = crate::network::proxy::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) TwitterXMediaBatchDownloader/1.0")
        .connect_timeout(crate::network::timeouts::connect())
        .build()
        .map_err(|error| format!("Could not initialize the downloader: {error}"))?;
    if convert_gif && item.media_type == "animated_gif" {
        crate::updates::ffmpeg::ensure_available(reporter.window(), cancel.clone(), true).await?;
    }
    let metadata_tool = if policy.embed_metadata && metadata_eligible(&item, convert_gif) {
        Some(crate::download::metadata::ensure_available(reporter.window(), cancel.clone()).await?)
    } else {
        None
    };
    let mut selected = item.clone();
    selected.url = selected_media_url(&item, &video_quality, &image_size);
    let shared = Shared {
        client,
        throttle,
        reporter,
        cancel: cancel.clone(),
    };
    let path = download_one_with_policy(
        &shared,
        &selected,
        &output_dir,
        item.media_index,
        &filename_format,
        None,
        retry_attempts,
    )
    .await
    .map_err(|error| match error {
        DownloadError::Cancelled => "Download cancelled.".to_owned(),
        DownloadError::Failed(message) | DownloadError::Transient(message, _) => message,
    })?;
    if convert_gif && item.media_type == "animated_gif" {
        crate::download::gifs::convert_download(&path, gif_options, cancel)
            .await
            .map(|path| (path, None))
    } else {
        let warning =
            crate::download::metadata::tag_download(metadata_tool.as_deref(), &path, &item, cancel)
                .await;
        Ok((path, warning))
    }
}

#[derive(Debug)]
enum DownloadError {
    Cancelled,
    Failed(String),
    Transient(String, Option<Duration>),
}

pub fn matches_download_scope(
    _index: usize,
    item: &MediaCandidate,
    kind: &str,
    selected: &HashSet<usize>,
) -> bool {
    if kind == "selected" {
        selected.contains(&item.media_index)
    } else {
        crate::media::results::matches_filter(
            &item.media_type,
            crate::media::results::post_flags(item.is_repost, item.is_reply, item.is_quote),
            kind,
        )
    }
}

#[derive(Clone)]
struct TransferSlot {
    metrics: Arc<Mutex<BatchMetrics>>,
    slot: usize,
}

#[derive(Clone, Default)]
struct TransferAmount {
    downloaded: u64,
    total: Option<u64>,
}

#[derive(Default)]
struct BatchMetrics {
    transfers: Vec<TransferAmount>,
    saved: usize,
    failed: usize,
}

impl BatchMetrics {
    fn detail(&self) -> String {
        let downloaded = self
            .transfers
            .iter()
            .map(|transfer| transfer.downloaded)
            .sum::<u64>();
        let total = self
            .transfers
            .iter()
            .map(|transfer| transfer.total)
            .collect::<Option<Vec<_>>>()
            .map(|sizes| sizes.into_iter().sum::<u64>());
        let bytes = transfer_detail(downloaded, total);
        let failed = if self.failed > 0 {
            format!(" · {} failed", self.failed)
        } else {
            String::new()
        };
        format!(
            "{} / {} files saved{failed} · {bytes}",
            self.saved,
            self.transfers.len()
        )
    }
}

pub fn format_bytes(bytes: u64) -> String {
    let mut value = bytes as f64;
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut index = 0;
    while value >= 1000.0 && index < units.len() - 1 {
        value /= 1000.0;
        index += 1;
    }
    if index == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", units[index])
    }
}

fn transfer_detail(downloaded: u64, total: Option<u64>) -> String {
    match total {
        Some(total) => format!(
            "{} / {} downloaded",
            format_bytes(downloaded),
            format_bytes(total)
        ),
        None => format!("{} downloaded", format_bytes(downloaded)),
    }
}

/// Downloads `item` as media 0 with no pacing, for tests.
#[cfg(test)]
async fn download_one(
    client: &reqwest::Client,
    item: &MediaCandidate,
    output_dir: &Path,
    filename_format: &str,
    reporter: Progress,
    cancel: Arc<AtomicBool>,
    retry_attempts: usize,
) -> Result<PathBuf, DownloadError> {
    let shared = Shared {
        client: client.clone(),
        throttle: crate::download::policy::Throttle::new(Default::default()),
        reporter,
        cancel,
    };
    download_one_with_policy(
        &shared,
        item,
        output_dir,
        0,
        filename_format,
        None,
        retry_attempts,
    )
    .await
}

async fn download_one_with_policy(
    shared: &Shared,
    item: &MediaCandidate,
    output_dir: &Path,
    index: usize,
    filename_format: &str,
    aggregate: Option<TransferSlot>,
    retry_attempts: usize,
) -> Result<PathBuf, DownloadError> {
    let Shared {
        reporter, cancel, ..
    } = shared;
    let retries = retry_attempts.min(5);
    for attempt in 0..=retries {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        match download_attempt(
            shared,
            item,
            output_dir,
            index,
            filename_format,
            aggregate.clone(),
        )
        .await
        {
            Err(DownloadError::Transient(message, retry_after)) if attempt < retries => {
                if let Some(slot) = &aggregate {
                    slot.metrics
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .transfers[slot.slot] = TransferAmount::default();
                }
                let delay = retry_after
                    .unwrap_or_else(|| Duration::from_millis(500 * (1 << attempt)))
                    .min(Duration::from_secs(60));
                crate::platform::logging::warn(format!(
                    "Retrying media {} (attempt {}/{}): {message}",
                    index + 1,
                    attempt + 2,
                    retries + 1
                ));
                let message = format!(
                    "Retrying file {} · attempt {} of {}…",
                    index + 1,
                    attempt + 2,
                    retries + 1
                );
                reporter.message(message);
                tokio::select! {
                    _ = sleep(delay) => {},
                    _ = wait_for_cancel(cancel.clone()) => return Err(DownloadError::Cancelled),
                }
            }
            Err(DownloadError::Transient(message, _)) => {
                return Err(DownloadError::Failed(message));
            }
            result => return result,
        }
    }
    unreachable!()
}

async fn download_attempt(
    shared: &Shared,
    item: &MediaCandidate,
    output_dir: &Path,
    index: usize,
    filename_format: &str,
    aggregate: Option<TransferSlot>,
) -> Result<PathBuf, DownloadError> {
    let Shared {
        client,
        throttle,
        reporter,
        cancel,
    } = shared;
    if item.media_type == "text" {
        return download_text(item, output_dir, index, filename_format, cancel, aggregate).await;
    }
    if !throttle.request(cancel).await {
        return Err(DownloadError::Cancelled);
    }
    let response = tokio::select! {
        result = tokio::time::timeout(crate::network::timeouts::http(),client.get(&item.url).header(reqwest::header::REFERER, "https://x.com/").send()) => match result {
            Ok(result)=>result.map_err(|error| {if error.is_builder(){DownloadError::Failed(error.to_string())}else{DownloadError::Transient(error.to_string(),None)}})?,
            Err(_)=>return Err(DownloadError::Transient("HTTP request timed out.".into(),None)),
        },
        _ = wait_for_cancel(cancel.clone()) => return Err(DownloadError::Cancelled),
    };
    let status = response.status();
    if !status.is_success() {
        if status.as_u16() == 408 || status.as_u16() == 429 || status.is_server_error() {
            let delay = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(retry_after_delay);
            return Err(DownloadError::Transient(format!("HTTP {status}"), delay));
        }
        return Err(DownloadError::Failed(format!("HTTP {status}")));
    }
    let length = response.content_length();
    if let Some(slot) = &aggregate {
        slot.metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .transfers[slot.slot]
            .total = length;
    }
    if let Some(slot) = &aggregate {
        let detail = slot
            .metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .detail();
        reporter.detail(detail);
    }
    let (output_path, part_path, mut file) =
        reserve(item, output_dir, index, filename_format).await?;
    // The first chunk is always shown; later ones at most every 60 ms.
    let mut last_progress: Option<std::time::Instant> = None;
    let mut stream = response.bytes_stream();
    let mut downloaded = 0u64;
    while let Some(next) = tokio::select! {
        next = tokio::time::timeout(crate::network::timeouts::http(),stream.next()) => match next {
            Ok(next)=>next,
            Err(_)=>{drop(file);let _=tokio::fs::remove_file(&part_path).await;return Err(DownloadError::Transient("HTTP read timed out.".into(),None));}
        },
        _ = wait_for_cancel(cancel.clone()) => {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(DownloadError::Cancelled);
        }
    } {
        let chunk = match next {
            Ok(chunk) => chunk,
            Err(error) => {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(DownloadError::Transient(error.to_string(), None));
            }
        };
        if !throttle.consume(chunk.len(), cancel).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(DownloadError::Cancelled);
        }
        if let Err(error) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(DownloadError::Failed(error.to_string()));
        }
        downloaded += chunk.len() as u64;
        let fraction = length
            .filter(|length| *length > 0)
            .map(|length| (downloaded as f32 / length as f32).min(1.0))
            .unwrap_or(0.0);
        if let Some(slot) = &aggregate {
            slot.metrics
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .transfers[slot.slot]
                .downloaded = downloaded;
        }
        if last_progress.is_none_or(|at| at.elapsed() >= Duration::from_millis(60))
            || fraction >= 1.0
        {
            if let Some(slot) = &aggregate {
                let detail = slot
                    .metrics
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .detail();
                reporter.detail(detail);
            }
            last_progress = Some(std::time::Instant::now());
        }
    }
    if let Err(error) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(DownloadError::Failed(error.to_string()));
    }
    drop(file);
    if let Err(error) = tokio::fs::rename(&part_path, &output_path).await {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(DownloadError::Failed(error.to_string()));
    }
    if let Some(slot) = &aggregate {
        let detail = slot
            .metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .detail();
        reporter.detail(detail);
    }
    Ok(output_path)
}

/// Picks the file name for `item` and reserves it by creating its `.part`
/// file, so parallel downloads with the same name template never share a
/// destination. Returns the final path, the `.part` path and the open file.
async fn reserve(
    item: &MediaCandidate,
    directory: &Path,
    index: usize,
    format: &str,
) -> Result<(PathBuf, PathBuf, tokio::fs::File), DownloadError> {
    loop {
        let output = directory.join(media_filename(item, index, directory, format));
        let part = part_file(&output);
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .await
        {
            Ok(file) => {
                // Another download may have finished under this name after it
                // was picked: its `.part` is gone, so creating ours succeeded,
                // and renaming ours later would overwrite its file.
                if tokio::fs::try_exists(&output).await.unwrap_or(false) {
                    drop(file);
                    let _ = tokio::fs::remove_file(&part).await;
                    continue;
                }
                return Ok((output, part, file));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(DownloadError::Failed(error.to_string())),
        }
    }
}

async fn download_text(
    item: &MediaCandidate,
    directory: &Path,
    index: usize,
    format: &str,
    cancel: &AtomicBool,
    aggregate: Option<TransferSlot>,
) -> Result<PathBuf, DownloadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::Cancelled);
    }
    let (output, part, mut file) = reserve(item, directory, index, format).await?;
    let bytes = format!("{}\n", item.tweet_text).into_bytes();
    let result = async {
        file.write_all(&bytes).await?;
        file.flush().await
    }
    .await;
    drop(file);
    if let Err(error) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(DownloadError::Failed(error.to_string()));
    }
    if cancel.load(Ordering::Relaxed) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(DownloadError::Cancelled);
    }
    if let Err(error) = tokio::fs::rename(&part, &output).await {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(DownloadError::Failed(error.to_string()));
    }
    if let Some(slot) = aggregate {
        slot.metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .transfers[slot.slot] = TransferAmount {
            downloaded: bytes.len() as u64,
            total: Some(bytes.len() as u64),
        };
    }
    Ok(output)
}

fn retry_after_delay(value: &str) -> Option<Duration> {
    let seconds = value.parse::<u64>().ok().or_else(|| {
        let when = chrono::DateTime::parse_from_rfc2822(value).ok()?;
        Some((when.timestamp() - chrono::Utc::now().timestamp()).max(0) as u64)
    })?;
    Some(Duration::from_secs(seconds.min(60)))
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use std::collections::HashMap;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn retries_transient_responses_and_partial_streams_but_not_404_and_can_cancel_backoff() {
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
        let counts = requests.clone();
        let waiting = Arc::new(tokio::sync::Notify::new());
        let notification = waiting.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 2048];
                let length = socket.read(&mut request).await.unwrap();
                let path = String::from_utf8_lossy(&request[..length])
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_owned();
                let attempt = {
                    let mut counts = counts.lock().unwrap();
                    let count = counts.entry(path.clone()).or_default();
                    *count += 1;
                    *count
                };
                let response = match (path.as_str(), attempt) {
                    ("/retry.jpg", 1) => b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice(),
                    ("/retry.jpg", 2) => b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nbad".as_slice(),
                    ("/retry.jpg", _) => b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\ncomplete".as_slice(),
                    ("/not-found.jpg", _) => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice(),
                    ("/cancel.jpg", _) => b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 60\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice(),
                    _ => b"HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice(),
                };
                socket.write_all(response).await.unwrap();
                if path == "/cancel.jpg" {
                    notification.notify_one();
                }
            }
        });
        let client = reqwest::Client::new();
        let item = |path: &str| MediaCandidate {
            url: format!("http://{address}/{path}.jpg"),
            media_type: "photo".into(),
            username: path.into(),
            ..Default::default()
        };
        let (reporter, events) = crate::download::progress::Progress::recording();
        let successful = download_one(
            &client,
            &item("retry"),
            &fixture.0,
            "{handle}",
            reporter,
            Arc::new(AtomicBool::new(false)),
            2,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(successful).unwrap(), b"complete");
        assert_eq!(requests.lock().unwrap()["/retry.jpg"], 3);
        // Each retry is shown in the status line, without moving the progress bar.
        let retries = [
            "Retrying file 1 · attempt 2 of 3…",
            "Retrying file 1 · attempt 3 of 3…",
        ]
        .map(|text| crate::download::progress::Event::Status {
            text: text.into(),
            progress: None,
        });
        assert_eq!(*events.lock().unwrap(), retries);
        assert!(
            download_one(
                &client,
                &item("not-found"),
                &fixture.0,
                "{handle}",
                crate::download::progress::Progress::recording().0,
                Arc::new(AtomicBool::new(false)),
                5
            )
            .await
            .is_err()
        );
        assert_eq!(requests.lock().unwrap()["/not-found.jpg"], 1);
        assert!(
            download_one(
                &client,
                &item("no-retry"),
                &fixture.0,
                "{handle}",
                crate::download::progress::Progress::recording().0,
                Arc::new(AtomicBool::new(false)),
                0
            )
            .await
            .is_err()
        );
        assert_eq!(requests.lock().unwrap()["/no-retry.jpg"], 1);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let folder = fixture.0.clone();
        let candidate = item("cancel");
        let task = tokio::spawn(async move {
            download_one(
                &client,
                &candidate,
                &folder,
                "{handle}",
                crate::download::progress::Progress::recording().0,
                flag,
                5,
            )
            .await
        });
        waiting.notified().await;
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(500), task)
                .await
                .unwrap()
                .unwrap(),
            Err(DownloadError::Cancelled)
        ));
        assert_eq!(requests.lock().unwrap()["/cancel.jpg"], 1);
        assert_eq!(std::fs::read_dir(&fixture.0).unwrap().count(), 1);
        server.abort();
    }
}

pub fn new_history_id() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{millis}")
}

async fn wait_for_cancel(cancel: Arc<AtomicBool>) {
    while !cancel.load(Ordering::Relaxed) {
        sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod quality_tests {
    use super::*;
    #[test]
    fn download_details_do_not_present_partial_known_sizes_as_the_batch_total() {
        let mut metrics = BatchMetrics {
            transfers: vec![
                TransferAmount {
                    downloaded: 250_000,
                    total: Some(1_000_000),
                },
                TransferAmount {
                    downloaded: 125_000,
                    total: None,
                },
            ],
            saved: 1,
            failed: 0,
        };
        assert_eq!(metrics.detail(), "1 / 2 files saved · 375.0 KB downloaded");
        metrics.transfers[1].total = Some(2_000_000);
        assert_eq!(
            metrics.detail(),
            "1 / 2 files saved · 375.0 KB / 3.0 MB downloaded"
        );
        metrics.failed = 1;
        assert!(metrics.detail().contains("1 failed"));
        assert_eq!(transfer_detail(4096, None), "4.1 KB downloaded");
        assert_eq!(
            transfer_detail(4096, Some(8192)),
            "4.1 KB / 8.2 KB downloaded"
        );
    }
    #[test]
    fn photo_previews_use_original_sources_without_changing_grid_thumbnails() {
        let item = MediaCandidate {
            media_type: "photo".into(),
            url: "https://pbs.twimg.com/media/demo?format=png&name=small".into(),
            preview_url: "https://pbs.twimg.com/media/demo?format=png&name=large".into(),
            image_variants: vec![
                ImageVariant {
                    name: "360x360".into(),
                    url: "https://pbs.twimg.com/media/demo?format=png&name=360x360".into(),
                },
                ImageVariant {
                    name: "orig".into(),
                    url: "https://cdn.example.test/original.png".into(),
                },
            ],
            ..Default::default()
        };
        let row = to_ui_rows(std::slice::from_ref(&item)).pop().unwrap();
        assert_eq!(row.preview_url, item.image_variants[1].url);
        assert_eq!(row.thumbnail_url, item.image_variants[0].url);
        let mut legacy = item;
        legacy.image_variants.clear();
        assert_eq!(
            photo_preview_url(&legacy),
            "https://pbs.twimg.com/media/demo?format=png&name=orig"
        );
        legacy.url.clear();
        assert_eq!(
            photo_preview_url(&legacy),
            "https://pbs.twimg.com/media/demo?format=png&name=orig"
        );
        assert_eq!(
            detail_preview_url(
                &serde_json::json!({"type":"photo"}),
                &[
                    ImageVariant {
                        name: "large".into(),
                        url: "large.jpg".into()
                    },
                    ImageVariant {
                        name: "orig".into(),
                        url: "original.jpg".into()
                    },
                ]
            ),
            "original.jpg"
        );
    }

    #[test]
    fn profile_sizes_and_thumbnail_quality_use_the_requested_variants() {
        let json = r#"{"account":{"username":"demo","avatar":"https://pbs.twimg.com/profile_images/1/a_normal.jpg","avatar_variants":[{"name":"orig","url":"https://pbs.twimg.com/profile_images/1/a.jpg"},{"name":"400x400","url":"https://pbs.twimg.com/profile_images/1/a_400x400.jpg"}],"banner":"https://pbs.twimg.com/profile_banners/1/123"}}"#;
        assert!(
            profile_image_url(json, "avatar", "400x400")
                .unwrap()
                .contains("_400x400.jpg")
        );
        assert!(
            profile_image_url(json, "avatar", "orig")
                .unwrap()
                .ends_with("/a.jpg")
        );
        assert!(
            profile_image_url(json, "banner", "600x200")
                .unwrap()
                .ends_with("/600x200")
        );
        assert_eq!(
            original_profile_image_url(
                "banner",
                "https://pbs.twimg.com/profile_banners/1/123/1500x500"
            ),
            "https://pbs.twimg.com/profile_banners/1/123"
        );
        assert_eq!(
            original_profile_image_url("banner", "https://example.test/banner/600x200"),
            "https://example.test/banner/600x200"
        );
        assert_eq!(
            original_profile_image_url(
                "avatar",
                "https://pbs.twimg.com/profile_images/1/a_normal.jpg"
            ),
            "https://pbs.twimg.com/profile_images/1/a.jpg"
        );
        let item = MediaCandidate {
            thumb_url: "https://pbs.twimg.com/media/test?format=jpg&name=small".into(),
            ..Default::default()
        };
        assert!(thumbnail_url(&item).contains("name=360x360"));
        let variants = vec![
            ImageVariant {
                name: "360x360".into(),
                url: "https://pbs.twimg.com/media/test?name=360x360".into(),
            },
            ImageVariant {
                name: "large".into(),
                url: "https://pbs.twimg.com/media/test?name=large".into(),
            },
        ];
        assert_eq!(
            thumb_url(&serde_json::json!({}), &variants),
            variants[0].url
        );
        assert_eq!(
            detail_preview_url(&serde_json::json!({"type":"photo"}), &variants),
            variants[1].url
        );
        assert!(
            fallback_thumbnail_url("https://video.twimg.com/tweet_video/abc.mp4")
                .contains("tweet_video_thumb/abc?format=jpg&name=360x360")
        );
        assert_eq!(
            image_url_with_size("https://example.test/image.png", "large"),
            "https://example.test/image.png"
        );
        let old: AppSettings = serde_json::from_str(r#"{"image_size":"large"}"#).unwrap();
        assert_eq!(old.avatar_size, "orig");
        assert_eq!(old.banner_size, "orig");
        assert_eq!(old.concurrent_downloads, 1);
        assert_eq!(old.theme_preset, "catppuccin");
        assert!(!old.separate_media_folders);
        assert_eq!(
            (
                old.download_speed_kib,
                old.download_delay_ms,
                old.download_jitter_ms
            ),
            (0, 0, 0)
        );
        assert_eq!((old.fetch_delay_ms, old.fetch_jitter_ms), (0, 0));
        assert!(
            !old.rotate_auth_tokens,
            "older settings never switch tokens on their own"
        );
        assert!(old.output_dir.is_none());
        assert!(!old.convert_gif);
        assert_eq!(old.gif_quality, "fast");
        assert_eq!(old.gif_resolution, "original");
    }

    #[tokio::test]
    async fn filtered_downloads_request_all_matching_media_and_preserve_other_results() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let saved = fixture.0.join("already-saved.jpg");
        std::fs::write(&saved, b"existing").unwrap();
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let received = requests.clone();
        let server_task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = server.accept().await.unwrap();
                let mut buffer = [0; 4096];
                let count = socket.read(&mut buffer).await.unwrap();
                let path = String::from_utf8_lossy(&buffer[..count])
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_owned();
                received.lock().unwrap().push(path);
                socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nDATA",
                    )
                    .await
                    .unwrap();
            }
        });
        let candidates = (0..40)
            .map(|index| MediaCandidate {
                url: format!("http://{address}/{index}.jpg"),
                media_index: index * 3,
                media_type: if index < 36 {
                    "photo"
                } else if index < 38 {
                    "video"
                } else {
                    "animated_gif"
                }
                .into(),
                username: "filter-test".into(),
                status: if index == 0 {
                    "Saved"
                } else if index == 39 {
                    "Failed"
                } else {
                    "Ready"
                }
                .into(),
                saved_path: if index == 0 {
                    saved.to_string_lossy().into_owned()
                } else {
                    String::new()
                },
                ..Default::default()
            })
            .collect::<Vec<_>>();
        for kind in ["photo", "video", "animated_gif", "all", "selected"] {
            let expected_indices = match kind {
                "photo" => (1..36).collect::<Vec<_>>(),
                "video" => (36..38).collect(),
                "animated_gif" => (38..40).collect(),
                "all" => (1..40).collect(),
                "selected" => vec![2, 34, 36, 39],
                _ => unreachable!(),
            };
            requests.lock().unwrap().clear();
            let backend = Arc::new(Mutex::new(BackendState {
                candidates: candidates.clone(),
                ..Default::default()
            }));
            let summary = download_all(
                candidates.clone(),
                kind,
                if kind == "selected" {
                    [0, 2, 34, 36, 39]
                        .into_iter()
                        .map(|index| candidates[index].media_index)
                        .collect()
                } else {
                    Vec::new()
                },
                crate::download::engine::SaveOptions {
                    output_dir: fixture.0.join(kind),
                    filename_format: "{handle}_{index}".into(),
                    folder_name_format: "{handle}".into(),
                    folder_name_override: None,
                    video_quality: "highest".into(),
                    image_size: "orig".into(),
                    concurrent_downloads: 3,
                    retry_attempts: 2,
                    convert_gif: false,
                    gif_options: crate::download::gifs::Options::default(),
                    policy: crate::download::policy::Options::default(),
                },
                backend.clone(),
                crate::download::progress::Progress::recording().0,
                Arc::new(AtomicBool::new(false)),
            )
            .await;
            let mut expected = expected_indices
                .iter()
                .map(|index| format!("/{index}.jpg"))
                .collect::<Vec<_>>();
            let mut actual = requests.lock().unwrap().clone();
            expected.sort();
            actual.sort();
            assert_eq!(actual, expected, "Wrong files downloaded for {kind}");
            assert_eq!(summary.progress, 100.0);
            let state = backend.lock().unwrap();
            assert_eq!(state.candidates.len(), candidates.len());
            for (index, (item, original)) in state.candidates.iter().zip(&candidates).enumerate() {
                assert_eq!(item.media_index, original.media_index);
                if expected_indices.contains(&index) {
                    assert!(crate::download::saved_files::exists(item));
                    assert_eq!(std::fs::read(&item.saved_path).unwrap(), b"DATA");
                } else {
                    assert_eq!(item.status, original.status);
                    assert_eq!(item.saved_path, original.saved_path);
                }
            }
        }
        server_task.abort();
        assert_eq!(std::fs::read(saved).unwrap(), b"existing");
    }

    #[tokio::test]
    async fn parallel_downloads_preserve_unique_files_with_identical_names() {
        use std::sync::atomic::AtomicUsize;
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let seen = peak.clone();
        let task = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            for _ in 0..12 {
                let (mut socket, _) = server.accept().await.unwrap();
                let active = active.clone();
                let peak = peak.clone();
                tasks.spawn(async move {
                    let mut request = [0; 4096]; assert!(socket.read(&mut request).await.unwrap()>0);
                    let count = active.fetch_add(1, Ordering::AcqRel) + 1; peak.fetch_max(count, Ordering::AcqRel);
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nDATA").await.unwrap();
                    active.fetch_sub(1, Ordering::AcqRel);
                });
            }
            while tasks.join_next().await.is_some() {}
        });
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "parallel-test-{}-{}",
                std::process::id(),
                new_history_id()
            ));
        let items = (0..12)
            .map(|index| MediaCandidate {
                media_index: index,
                url: format!("http://{address}/{index}.jpg"),
                username: "same".into(),
                status: "Ready".into(),
                media_type: "photo".into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let backend = Arc::new(Mutex::new(BackendState {
            candidates: items.clone(),
            ..Default::default()
        }));
        let (reporter, events) = crate::download::progress::Progress::recording();
        let result = download_all(
            items,
            "all",
            Vec::new(),
            crate::download::engine::SaveOptions {
                output_dir: directory.clone(),
                filename_format: "{handle}".into(),
                folder_name_format: "{handle}".into(),
                folder_name_override: None,
                video_quality: "highest".into(),
                image_size: "original".into(),
                concurrent_downloads: 8,
                retry_attempts: 2,
                convert_gif: false,
                gif_options: crate::download::gifs::Options::default(),
                policy: crate::download::policy::Options::default(),
            },
            backend.clone(),
            reporter,
            Arc::new(AtomicBool::new(false)),
        )
        .await;
        task.await.unwrap();
        assert_eq!(result.progress, 100.0);
        assert!(seen.load(Ordering::Acquire) > 5 && seen.load(Ordering::Acquire) <= 8);
        // While downloading, only changed rows are sent: each file once, in
        // batches of 8, and one full refresh at the end.
        use crate::download::progress::Event;
        let events = events.lock().unwrap();
        let patches = events
            .iter()
            .filter_map(|event| match event {
                Event::ChangedRows(rows) => Some(rows.len()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(patches, [8, 4]);
        let full = events
            .iter()
            .filter(|event| matches!(event, Event::Rows(_)))
            .count();
        assert_eq!(full, 1);
        assert!(matches!(events.last(), Some(Event::Progress(100.0))));
        let paths = backend
            .lock()
            .unwrap()
            .candidates
            .iter()
            .map(|item| item.saved_path.clone())
            .collect::<HashSet<_>>();
        assert_eq!(paths.len(), 12);
        for path in paths {
            assert_eq!(std::fs::read(path).unwrap(), b"DATA");
        }
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    #[tokio::test]
    async fn type_folders_and_shared_pacing_apply_to_real_parallel_requests() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let starts = Arc::new(Mutex::new(Vec::new()));
        let observed = starts.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = server.accept().await.unwrap();
                let mut request = [0; 2048];
                assert!(socket.read(&mut request).await.unwrap() > 0);
                observed.lock().unwrap().push(tokio::time::Instant::now());
                tokio::spawn(async move {
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 8192\r\nConnection: close\r\n\r\n",
                        )
                        .await
                        .unwrap();
                    socket.write_all(&vec![42; 8192]).await.unwrap();
                });
            }
        });
        let candidates = [("photo", "jpg"), ("video", "mp4"), ("animated_gif", "mp4")]
            .into_iter()
            .enumerate()
            .map(|(index, (kind, ext))| MediaCandidate {
                url: format!("http://{address}/{index}.{ext}"),
                media_type: kind.into(),
                username: "demo".into(),
                media_index: index,
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let backend = Arc::new(Mutex::new(BackendState::default()));
        let started = tokio::time::Instant::now();
        let summary = download_all(
            candidates,
            "all",
            Vec::new(),
            crate::download::engine::SaveOptions {
                output_dir: fixture.0.clone(),
                filename_format: "{type}_{index}".into(),
                folder_name_format: "{handle}".into(),
                folder_name_override: None,
                video_quality: "highest".into(),
                image_size: "original".into(),
                concurrent_downloads: 3,
                retry_attempts: 0,
                convert_gif: false,
                gif_options: crate::download::gifs::Options::default(),
                policy: crate::download::policy::Options {
                    separate_types: true,
                    embed_metadata: false,
                    speed_kib: 32,
                    delay_ms: 90,
                    jitter_ms: 50,
                },
            },
            backend.clone(),
            crate::download::progress::Progress::recording().0,
            Arc::new(AtomicBool::new(false)),
        )
        .await;
        assert!(
            summary.message.contains("Downloaded 3 media"),
            "{}",
            summary.message
        );
        assert!(started.elapsed() >= Duration::from_millis(700));
        let times = starts.lock().unwrap();
        assert_eq!(times.len(), 3);
        for pair in times.windows(2) {
            assert!(pair[1] - pair[0] >= Duration::from_millis(70));
        }
        for item in &backend.lock().unwrap().candidates {
            assert!(
                Path::new(&item.saved_path)
                    .parent()
                    .unwrap()
                    .ends_with(crate::download::policy::media_folder(&item.media_type))
            );
            assert_eq!(std::fs::read(&item.saved_path).unwrap().len(), 8192);
        }
        task.abort();
    }
}

#[cfg(test)]
mod metadata_download_tests {
    use super::*;
    #[tokio::test]
    async fn metadata_runs_in_single_and_batch_downloads_without_losing_failed_tags() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let Some(tool) = crate::download::metadata::use_fixture_tool() else {
            return;
        };
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let source = fixture.0.join("source.jpg");
        image::RgbImage::from_pixel(12, 12, image::Rgb([10, 20, 30]))
            .save(&source)
            .unwrap();
        let jpeg = Arc::new(std::fs::read(source).unwrap());
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = server.accept().await.unwrap();
                let bytes = jpeg.clone();
                tokio::spawn(async move {
                    let mut request = [0; 2048];
                    let n = socket.read(&mut request).await.unwrap();
                    let bad = String::from_utf8_lossy(&request[..n]).contains("bad.jpg");
                    let body = if bad {
                        &b"corrupt download"[..]
                    } else {
                        bytes.as_slice()
                    };
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).as_bytes()).await.unwrap();
                    socket.write_all(body).await.unwrap();
                });
            }
        });
        let item = MediaCandidate {
            url: format!("http://{address}/photo.jpg"),
            media_type: "photo".into(),
            username: "demo".into(),
            tweet_url: "https://x.com/demo/status/123".into(),
            tweet_text: "A saved post 世界 🐦".into(),
            ..Default::default()
        };
        let policy = crate::download::policy::Options {
            embed_metadata: true,
            ..Default::default()
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (single, warning) = download_selected_file(
            item.clone(),
            crate::download::engine::SaveOptions {
                output_dir: fixture.0.clone(),
                filename_format: "single".into(),
                folder_name_format: "{handle}".into(),
                folder_name_override: None,
                video_quality: "highest".into(),
                image_size: "original".into(),
                retry_attempts: 0,
                convert_gif: false,
                gif_options: crate::download::gifs::Options::default(),
                policy,
                ..Default::default()
            },
            crate::download::progress::Progress::recording().0,
            cancel.clone(),
        )
        .await
        .unwrap();
        assert!(warning.is_none());
        let mut read = tokio::process::Command::new(&tool);
        read.args(["-j", "-Comment"]).arg(&single);
        #[cfg(windows)]
        read.creation_flags(0x08000000);
        let result = read.output().await.unwrap();
        let tags: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(
            tags[0]["Comment"],
            crate::download::metadata::comment(&item)
        );
        let mut bad = item.clone();
        bad.url = format!("http://{address}/bad.jpg");
        bad.media_index = 1;
        let state = Arc::new(Mutex::new(BackendState::default()));
        let summary = download_all(
            vec![item, bad],
            "all",
            Vec::new(),
            crate::download::engine::SaveOptions {
                output_dir: fixture.0.clone(),
                filename_format: "batch_{index}".into(),
                folder_name_format: "{handle}".into(),
                folder_name_override: None,
                video_quality: "highest".into(),
                image_size: "original".into(),
                concurrent_downloads: 2,
                retry_attempts: 0,
                convert_gif: false,
                gif_options: crate::download::gifs::Options::default(),
                policy,
            },
            state.clone(),
            crate::download::progress::Progress::recording().0,
            cancel,
        )
        .await;
        assert!(
            summary.message.contains("Metadata failed for 1 file(s)"),
            "{}",
            summary.message
        );
        assert!(
            state
                .lock()
                .unwrap()
                .candidates
                .iter()
                .all(|item| item.status == "Saved" && Path::new(&item.saved_path).is_file())
        );
        task.abort();
    }
}

#[cfg(test)]
mod text_tests {
    use super::*;
    #[tokio::test]
    async fn text_posts_keep_unicode_and_download_without_http_or_overwriting_existing_files() {
        let response = json!({"account":{"username":"demo"},"tweets":[
            {"tweet_id":"1","text":"こんにちは café\nsecond line","author":{"username":"demo"},"media":[]},
            {"tweet_id":"2","text":"caption","media":[{"type":"video","variants":[{"content_type":"video/mp4","url":"https://video.twimg.com/ext_tw_video/2/clip.mp4","bitrate":100}]}]},
            {"tweet_id":"3","text":"   ","media":[]}
        ]});
        let items = collect_media(&response);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].media_type, "text");
        assert_eq!(items[1].media_type, "video");
        assert_eq!(file_extension(&items[0]), "txt");
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = reqwest::Client::new();
        let call = || {
            download_one(
                &client,
                &items[0],
                &fixture.0,
                "same",
                crate::download::progress::Progress::recording().0,
                cancel.clone(),
                0,
            )
        };
        let (first, second) = tokio::join!(call(), call());
        let first = first.unwrap();
        let second = second.unwrap();
        assert_ne!(first, second);
        assert_eq!(
            tokio::fs::read_to_string(&first).await.unwrap(),
            "こんにちは café\nsecond line\n"
        );
        assert!(first.extension().is_some_and(|ext| ext == "txt"));
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(call().await, Err(DownloadError::Cancelled)));
        assert!(std::fs::read_dir(&fixture.0).unwrap().all(|file| {
            !file
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".part")
        }));
    }
}

#[cfg(test)]
mod reservation_tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn simultaneous_downloads_with_one_name_never_overwrite_each_other() {
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let client = reqwest::Client::new();
        let downloads = (0..40).map(|number| {
            let item = MediaCandidate {
                media_type: "text".into(),
                username: "same".into(),
                tweet_text: format!("post {number}"),
                ..Default::default()
            };
            let (client, folder) = (client.clone(), fixture.0.clone());
            tokio::spawn(async move {
                download_one(
                    &client,
                    &item,
                    &folder,
                    "same",
                    crate::download::progress::Progress::recording().0,
                    Arc::new(AtomicBool::new(false)),
                    0,
                )
                .await
                .unwrap()
            })
        });
        let mut paths = HashSet::new();
        for download in downloads.collect::<Vec<_>>() {
            assert!(
                paths.insert(download.await.unwrap()),
                "two downloads shared a file"
            );
        }
        let mut texts = paths
            .iter()
            .map(|path| std::fs::read_to_string(path).unwrap())
            .collect::<Vec<_>>();
        texts.sort();
        let mut expected = (0..40)
            .map(|number| {
                format!(
                    "post {number}
"
                )
            })
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(texts, expected, "a file was overwritten");
    }
}

#[cfg(test)]
mod overall_progress_tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn chunk_updates_report_total_bytes_without_moving_overall_file_progress() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let fixture = crate::download::saved_files::tests::Fixture::new();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (paused, pause) = tokio::sync::oneshot::channel();
        let (release, resume) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let mut request = [0; 4096];
            let (mut first, _) = listener.accept().await.unwrap();
            let _request_len = first.read(&mut request).await.unwrap();
            first
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nDATA")
                .await
                .unwrap();
            drop(first);
            let (mut second, _) = listener.accept().await.unwrap();
            let _request_len = second.read(&mut request).await.unwrap();
            second
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(90)).await;
            second.write_all(b"DA").await.unwrap();
            paused.send(()).unwrap();
            let _ = resume.await;
            second.write_all(b"TA").await.unwrap();
        });
        let candidates = (0..2)
            .map(|index| MediaCandidate {
                username: "progress".into(),
                tweet_id: index.to_string(),
                media_index: index,
                media_type: "photo".into(),
                url: format!("http://{address}/{index}.jpg"),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let backend = Arc::new(Mutex::new(BackendState {
            candidates: candidates.clone(),
            ..Default::default()
        }));
        let app = crate::AppWindow::new().unwrap();
        app.set_progress(0.0);
        let task = tokio::spawn(download_all(
            candidates,
            "all",
            Vec::new(),
            crate::download::engine::SaveOptions {
                output_dir: fixture.0.clone(),
                filename_format: "{index}".into(),
                folder_name_format: "{handle}".into(),
                folder_name_override: None,
                video_quality: "highest".into(),
                image_size: "orig".into(),
                concurrent_downloads: 1,
                retry_attempts: 0,
                convert_gif: false,
                gif_options: crate::download::gifs::Options::default(),
                policy: crate::download::policy::Options::default(),
            },
            backend,
            crate::ui::progress::to_window(app.as_weak()),
            Arc::new(AtomicBool::new(false)),
        ));
        tokio::time::timeout(Duration::from_secs(5), pause)
            .await
            .unwrap()
            .unwrap();
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            crate::ui::runtime::pump(&ctx);
            if app.get_progress_detail().contains("6 B / 8 B downloaded") {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "No aggregate byte update: {}",
                app.get_progress_detail()
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(
            app.get_progress(),
            50.0,
            "A partial file moved the overall completion bar"
        );
        assert!(app.get_progress_detail().contains("1 / 2 files saved"));
        release.send(()).unwrap();
        assert_eq!(task.await.unwrap().progress, 100.0);
        server.await.unwrap();
        crate::ui::runtime::pump(&ctx);
        assert_eq!(app.get_progress(), 100.0);
        assert!(app.get_progress_detail().contains("2 / 2 files saved"));
    }
}
