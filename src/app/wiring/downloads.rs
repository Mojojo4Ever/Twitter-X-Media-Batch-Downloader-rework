use crate::AppWindow;
use crate::MediaSelection;
use crate::download::commands as downloads;
use crate::download::engine as downloader;
use crate::download::gifs as gif_conversion;
use crate::download::integrity as file_integrity;
use crate::download::policy as download_policy;
use crate::download::saved_files;
use crate::fetch::archives as fetch_archives;
use crate::history::db as history_db;
use crate::history::view_model as history_ui;
use crate::media::results as media_results;
use crate::platform::logging as session_log;
use std::{path::PathBuf, sync::atomic::Ordering};

use super::Handles;
use crate::app::notifications::show_toast;
use crate::app::settings::{image_size_value, special_download_folder_name, video_quality_value};

/// Downloading media, single items and profile images.
pub(in crate::app) fn downloads(app: &AppWindow, shared: &Handles) {
    let Handles {
        ui,
        backend,
        history,
        history_filter,
        cancel,
    } = shared;
    {
        let ui = ui.clone();
        let backend = backend.clone();
        let cancel = cancel.clone();
        app.on_download_profile_image(move |kind| {
            let Some(app) = ui.upgrade() else { return };
            if app.get_is_busy()
                || app.get_tool_update_busy()
                || !matches!(kind.as_str(), "avatar" | "banner")
            {
                return;
            }
            let json = backend
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .json
                .clone();
            let size = if kind == "avatar" {
                ["orig", "400x400", "200x200", "bigger", "normal"]
                    [app.get_avatar_size_index().clamp(0, 4) as usize]
            } else {
                ["orig", "1500x500", "600x200", "300x100"]
                    [app.get_banner_size_index().clamp(0, 3) as usize]
            }
            .to_owned();
            let output = PathBuf::from(app.get_output_dir().as_str());
            let folder_format = app.get_folder_name_format().to_string();
            let retry_attempts = app.get_retry_attempts().clamp(0, 5) as usize;
            let download_policy = download_policy::from_app(&app);
            cancel.store(false, Ordering::Relaxed);
            app.set_is_busy(true);
            app.set_progress(0.0);
            app.set_progress_detail("".into());
            app.set_status(format!("Downloading {kind}…"));
            let ui = ui.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                let result = downloader::download_profile_image(
                    json,
                    kind.to_string(),
                    size,
                    crate::download::engine::SaveOptions {
                        output_dir: output,
                        folder_name_format: folder_format,
                        retry_attempts,
                        policy: download_policy,
                        ..Default::default()
                    },
                    crate::ui::progress::to_window(ui.clone()),
                    cancel,
                )
                .await;
                let _ = ui.event_loop().invoke(move || {
                    if let Some(app) = ui.upgrade() {
                        app.set_is_busy(false);
                        match result {
                            Ok(path) => {
                                app.set_progress(100.0);
                                show_toast(&app, format!("Saved {}", path.display()), "info");
                            }
                            Err(error) => {
                                show_toast(&app, error, "error");
                            }
                        }
                        app.set_status("Ready for an X/Twitter URL.".into());
                    }
                });
            });
        });
    }

    {
        let ui = ui.clone();
        let cancel = cancel.clone();
        let backend = backend.clone();
        let history = history.clone();
        let history_filter = history_filter.clone();
        app.on_start_downloads(move |kind| {
            let Some(app) = ui.upgrade() else { return };
            if app.get_is_busy() || app.get_tool_update_busy() {
                return;
            }
            let prepared = backend.lock().unwrap().prepared_download;
            if !prepared {
                crate::history::open::prepare_download(
                    &app,
                    backend.clone(),
                    cancel.clone(),
                    kind.to_string(),
                    None,
                );
                return;
            }
            let candidates = {
                let mut state = backend.lock().unwrap();
                state.prepared_download = false;
                std::mem::take(&mut state.candidates)
            };
            if candidates.is_empty() {
                let message = "Extract media URLs before starting a download.";
                show_toast(&app, message, "error");
                return;
            }
            let media_filter = kind.to_string();
            let selected_indices = app
                .global::<MediaSelection>()
                .get_indices()
                .iter()
                .filter(|index| *index >= 0)
                .map(|index| index as usize)
                .collect::<Vec<_>>();
            let selected = selected_indices
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>();
            let pending_count = candidates
                .iter()
                .enumerate()
                .filter(|(index, item)| {
                    downloader::matches_download_scope(*index, item, &media_filter, &selected)
                        && item.status != "Saved"
                })
                .count();
            if pending_count == 0 {
                show_toast(&app, "All selected media files are already saved.", "info");
                return;
            }
            session_log::info(format!(
                "Downloading {pending_count} media item(s) from the {media_filter} filter."
            ));

            let output_dir = PathBuf::from(app.get_output_dir().as_str());
            let filename_format = app.get_filename_format().to_string();
            let folder_name_format = app.get_folder_name_format().to_string();
            let folder_name_override = special_download_folder_name(&app.get_source_url());
            let video_quality = video_quality_value(app.get_video_quality_index()).to_owned();
            let image_size = image_size_value(app.get_image_size_index()).to_owned();
            let convert_gif = app.get_convert_gif();
            let gif_options = gif_conversion::Options::from_indices(
                app.get_gif_quality_index(),
                app.get_gif_resolution_index(),
            );
            let concurrent_downloads = if app.get_concurrent_downloads_index() == 50 {
                0
            } else {
                (app.get_concurrent_downloads_index().clamp(0, 49) + 1) as usize
            };
            let retry_attempts = app.get_retry_attempts().clamp(0, 5) as usize;
            let download_policy = download_policy::from_app(&app);
            cancel.store(false, Ordering::Relaxed);
            app.set_is_busy(true);
            app.set_is_extracting(false);
            app.set_progress(0.0);
            app.set_progress_detail("".into());
            app.set_status(format!("Downloading {pending_count} media files…"));
            crate::ui::models::refresh_ui_model(&app, &candidates);

            let ui = ui.clone();
            let cancel = cancel.clone();
            let backend = backend.clone();
            let history = history.clone();
            let history_filter = history_filter.clone();
            let previously_saved = candidates
                .iter()
                .filter(|item| item.status == "Saved")
                .map(|item| item.saved_path.clone())
                .collect::<std::collections::HashSet<_>>();
            tokio::spawn(async move {
                let summary = downloader::download_all(
                    candidates,
                    &media_filter,
                    selected_indices,
                    crate::download::engine::SaveOptions {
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
                        policy: download_policy,
                    },
                    backend.clone(),
                    crate::ui::progress::to_window(ui.clone()),
                    cancel.clone(),
                )
                .await;
                let (history_id, updated_media) = {
                    let state = backend.lock().unwrap_or_else(|e| e.into_inner());
                    (state.history_id.clone(), state.candidates.clone())
                };
                let history_snapshot = if history_id.is_empty() {
                    None
                } else {
                    let mut entries = history.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    for (id, media) in fetch_archives::update_saved(&mut entries, &updated_media) {
                        history_db::save_media(id, media);
                    }
                    let saved = updated_media
                        .into_iter()
                        .filter(|item| {
                            saved_files::exists(item)
                                && !previously_saved.contains(&item.saved_path)
                        })
                        .collect();
                    downloads::record(&mut entries, &history_id, saved, &media_filter);
                    Some(entries.clone())
                };
                let history_snapshot =
                    crate::history::open::settle_history(&history, history_snapshot).await;
                if backend.lock().unwrap().stored_view.is_some() {
                    backend.lock().unwrap().candidates.clear();
                }
                let filter = history_filter
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let _ = ui.event_loop().invoke(move || {
                    if let Some(app) = ui.upgrade() {
                        if let Some(entries) = history_snapshot {
                            history_ui::refresh(&app, &entries, &filter.0, filter.1);
                        }
                        let toast_kind = if summary.message.contains(" failed.")
                            || summary.message.starts_with("Could not")
                        {
                            "error"
                        } else {
                            "info"
                        };
                        show_toast(&app, summary.message.clone(), toast_kind);
                        if toast_kind == "info" {
                            app.set_status(summary.message);
                        }
                        app.set_progress(summary.progress);
                        app.set_is_busy(false);
                        media_results::retain_pending_selection(&app);
                    }
                });
            });
        });
    }

    {
        let ui = ui.clone();
        let cancel = cancel.clone();
        let backend = backend.clone();
        let history = history.clone();
        let history_filter = history_filter.clone();
        app.on_download_selected_media(move |media_index| {
            let Some(app) = ui.upgrade() else { return };
            if app.get_is_busy() || app.get_tool_update_busy() {
                return;
            }
            let needs_prepare = {
                let state = backend.lock().unwrap();
                state.stored_view.is_some() && !state.prepared_download
            };
            if needs_prepare {
                crate::history::open::prepare_download(
                    &app,
                    backend.clone(),
                    cancel.clone(),
                    "selected".into(),
                    Some(media_index),
                );
                return;
            }
            backend.lock().unwrap().prepared_download = false;
            let (candidate, candidate_index, history_id) = {
                let mut state = backend.lock().unwrap_or_else(|e| e.into_inner());
                let Some((index, item)) = state
                    .candidates
                    .iter_mut()
                    .enumerate()
                    .find(|(_, item)| item.media_index == media_index.max(0) as usize)
                else {
                    let message = "This media item is no longer available.";
                    show_toast(&app, message, "error");
                    return;
                };
                saved_files::reconcile(std::slice::from_mut(item));
                (item.clone(), index, state.history_id.clone())
            };
            if saved_files::exists(&candidate) {
                return;
            }
            let output_dir = PathBuf::from(app.get_output_dir().as_str());
            let filename_format = app.get_filename_format().to_string();
            let folder_name_format = app.get_folder_name_format().to_string();
            let folder_name_override = special_download_folder_name(&app.get_source_url());
            let video_quality = video_quality_value(app.get_video_quality_index()).to_owned();
            let image_size = image_size_value(app.get_image_size_index()).to_owned();
            let convert_gif = app.get_convert_gif();
            let retry_attempts = app.get_retry_attempts().clamp(0, 5) as usize;
            let download_policy = download_policy::from_app(&app);
            let gif_options = gif_conversion::Options::from_indices(
                app.get_gif_quality_index(),
                app.get_gif_resolution_index(),
            );
            cancel.store(false, Ordering::Relaxed);
            app.set_is_busy(true);
            app.set_is_extracting(false);
            app.set_progress(0.0);
            app.set_progress_detail("".into());
            app.set_status(format!("Downloading {}…", candidate.tweet_id));

            let ui = ui.clone();
            let cancel = cancel.clone();
            let backend = backend.clone();
            let history = history.clone();
            let history_filter = history_filter.clone();
            tokio::spawn(async move {
                let result = downloader::download_selected_file(
                    candidate,
                    crate::download::engine::SaveOptions {
                        output_dir,
                        filename_format,
                        folder_name_format,
                        folder_name_override,
                        video_quality,
                        image_size,
                        retry_attempts,
                        convert_gif,
                        gif_options,
                        policy: download_policy,
                        ..Default::default()
                    },
                    crate::ui::progress::to_window(ui.clone()),
                    cancel.clone(),
                )
                .await;
                let signature = if let Ok((path, _)) = &result {
                    file_integrity::signature(path.clone(), cancel.clone()).await
                } else {
                    None
                };
                let download_succeeded = result.is_ok();
                let metadata_failed = result.as_ref().is_ok_and(|(_, warning)| warning.is_some());
                let (message, media) = match result {
                    Ok((path, warning)) => {
                        let media = {
                            let mut state = backend.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(item) = state.candidates.get_mut(candidate_index) {
                                item.status = "Saved".into();
                                item.integrity_error.clear();
                                item.saved_path = path.to_string_lossy().into_owned();
                                if let Some(signature) = &signature {
                                    signature.apply(item);
                                }
                            }
                            state.candidates.clone()
                        };
                        (
                            match warning {
                                Some(error) => {
                                    format!("Saved {}. Metadata failed: {error}", path.display())
                                }
                                None => format!("Saved {}", path.display()),
                            },
                            Some(media),
                        )
                    }
                    Err(error) => (error, None),
                };
                let history_snapshot = if let Some(media) = media.as_ref() {
                    let mut entries = history.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    for (id, media) in fetch_archives::update_saved(&mut entries, media) {
                        history_db::save_media(id, media);
                    }
                    downloads::record(
                        &mut entries,
                        &history_id,
                        vec![media[candidate_index].clone()],
                        "single",
                    );
                    Some(entries.clone())
                } else {
                    None
                };
                let history_snapshot =
                    crate::history::open::settle_history(&history, history_snapshot).await;
                if backend.lock().unwrap().stored_view.is_some() {
                    backend.lock().unwrap().candidates.clear();
                }
                let filter = history_filter
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let _ = ui.event_loop().invoke(move || {
                    if let Some(app) = ui.upgrade() {
                        if let Some(media) = media.as_ref() {
                            crate::ui::models::refresh_ui_model(&app, media);
                            media_results::retain_pending_selection(&app);
                            app.set_progress(100.0);
                        }
                        if let Some(entries) = history_snapshot {
                            history_ui::refresh(&app, &entries, &filter.0, filter.1);
                        }
                        let toast_kind = if metadata_failed {
                            "error"
                        } else if download_succeeded
                            || message.to_ascii_lowercase().contains("cancelled")
                        {
                            "info"
                        } else {
                            "error"
                        };
                        show_toast(&app, message.clone(), toast_kind);
                        if download_succeeded || toast_kind == "info" {
                            app.set_status(message);
                        }
                        app.set_is_busy(false);
                    }
                });
            });
        });
    }
}
