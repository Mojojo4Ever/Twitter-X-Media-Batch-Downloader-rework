use crate::AppWindow;
use crate::I18n;
use crate::MediaSelection;
use crate::download::engine as downloader;
use crate::fetch::request as fetch_request;
use crate::i18n;
use crate::platform::logging as session_log;
use std::sync::atomic::Ordering;

use super::Shared;
use crate::app::fetch::{
    current_profile_from_ui, empty_media_model, same_extraction_filters, spawn_extraction,
};
use crate::app::notifications::show_toast;

/// Starting, continuing and cancelling a fetch, and exporting its JSON.
pub(in crate::app) fn extraction(app: &AppWindow, shared: &Shared) {
    let Shared {
        ui,
        backend,
        history,
        history_filter,
        cancel,
    } = shared;
    {
        let ui = ui.clone();
        let cancel = cancel.clone();
        let backend = backend.clone();
        let history = history.clone();
        let history_filter = history_filter.clone();
        app.on_continue_extraction(move || {
            let Some(app) = ui.upgrade() else { return };
            if app.get_is_busy()
                || app.get_history_busy()
                || app.get_auth_check_busy()
                || app.get_tool_update_busy()
            {
                return;
            }
            if app.get_saved_auth_token().trim().is_empty() {
                let message = i18n::translate(
                    &app.global::<I18n>().get_language(),
                    "An X auth_token is required before extraction.",
                );
                show_toast(&app, message, "error");
                return;
            }
            let pending={let state=backend.lock().unwrap();state.stored_view.clone().filter(|_|state.fetch_json.is_none())};
            if let Some(view)=pending {
                cancel.store(false,Ordering::Relaxed);app.set_is_busy(true);app.set_status("Connecting to X…".into());
                let backend=backend.clone();let ui=ui.clone();let cancel=cancel.clone();
                tokio::task::spawn_blocking(move|| {
                    let result=view.response(true);
                    let _=ui.upgrade_in_event_loop(move|app|{
                        app.set_is_busy(false);
                        if cancel.load(Ordering::Relaxed){return;}
                        match result {Ok(json)=>{backend.lock().unwrap().fetch_json=Some(json);app.invoke_continue_extraction();},Err(error)=>show_toast(&app,format!("Could not restore fetch cursor data: {error}"),"error")}
                    });
                });return;
            }
            let (profile, cursor, previous_json, has_more) = {
                let data = backend.lock().unwrap_or_else(|e| e.into_inner());
                (
                    data.profile.clone(),
                    data.next_cursor.clone(),
                    data.pagination_json(),
                    data.has_more,
                )
            };
            let Some(mut profile) = profile else {
                let message = "Extract a timeline before continuing.";
                show_toast(&app, message, "error");
                return;
            };
            if !has_more || cursor.is_empty() {
                let message = "There are no more pages to continue.";
                show_toast(&app, message, "info");
                return;
            }
            if !same_extraction_filters(&current_profile_from_ui(&app), &profile) {
                let message =
                    "Restore the source and filters from the previous extraction before continuing.";
                show_toast(&app, message, "error");
                return;
            }
            profile.page_size = downloader::POSTS_PER_REQUEST;

            let options = downloader::ExtractionOptions {
                url: profile.url.clone(),
                media_timeline: profile.media_timeline,
                media_reposts: profile.media_reposts,
                auth_token: app.get_saved_auth_token().trim().to_owned(),
                max_posts: usize::MAX,
                page_size: downloader::POSTS_PER_REQUEST,
                media_type: profile.media_type.clone(),
                retweets: profile.retweets.clone(),
                no_videos: profile.no_videos,
                text_tweets: profile.text_tweets,
                cursor,
                previous_json: Some(previous_json),
                refresh_boundary: Default::default(),
            };
            session_log::info(format!(
                "Continuing extraction for {}.",
                options.url
            ));
            cancel.store(false, Ordering::Relaxed);
            app.set_is_busy(true);
            app.set_is_extracting(true);
            app.set_progress(0.0);
            app.set_progress_detail("".into());
            app.global::<MediaSelection>().invoke_clear();
            app.set_selected_media_index(-1);
            app.set_status("Continuing from the saved position…".into());
            spawn_extraction(
                ui.clone(),
                options,
                profile,
                backend.clone(),
                history.clone(),
                history_filter.clone(),
                cancel.clone(),
            );
        });
    }

    {
        let ui = ui.clone();
        let cancel = cancel.clone();
        let backend = backend.clone();
        let history = history.clone();
        let history_filter = history_filter.clone();
        app.on_start_extraction(move || {
            let Some(app) = ui.upgrade() else { return };
            app.invoke_sync_fetch_source(app.get_source_url());
            if app.get_batch_mode() {
                app.invoke_start_batch();
                return;
            }
            if app.get_is_busy()
                || app.get_history_busy()
                || app.get_auth_check_busy()
                || app.get_tool_update_busy()
            {
                return;
            }
            if app.get_saved_auth_token().trim().is_empty() {
                let message = i18n::translate(
                    &app.global::<I18n>().get_language(),
                    "An X auth_token is required before extraction.",
                );
                show_toast(&app, message, "error");
                return;
            }

            let input = app.get_source_url().trim().to_owned();
            if input.is_empty() {
                let message = "Enter an X/Twitter profile, search, or bookmarks URL.";
                show_toast(&app, message, "error");
                return;
            }

            let range = fetch_request::range_from_app(&app);
            let profile = match fetch_request::profile_from_app(&app, &input, &range) {
                Ok(profile) => profile,
                Err(error) => {
                    show_toast(&app, error, "error");
                    return;
                }
            };
            let options = downloader::ExtractionOptions {
                url: profile.url.clone(),
                media_timeline: profile.media_timeline,
                media_reposts: profile.media_reposts,
                auth_token: app.get_saved_auth_token().trim().to_owned(),
                max_posts: usize::MAX,
                page_size: downloader::POSTS_PER_REQUEST,
                media_type: profile.media_type.clone(),
                retweets: profile.retweets.clone(),
                no_videos: profile.no_videos,
                text_tweets: profile.text_tweets,
                cursor: String::new(),
                previous_json: None,
                refresh_boundary: Default::default(),
            };
            session_log::info(format!("Extraction started for {}.", options.url));

            cancel.store(false, Ordering::Relaxed);
            app.set_is_busy(true);
            app.set_is_extracting(true);
            app.set_progress(0.0);
            app.set_progress_detail("".into());
            app.set_status("Connecting to X…".into());
            app.set_media_items(empty_media_model());
            app.global::<MediaSelection>().invoke_clear();
            app.set_media_count(0);
            app.set_has_output(false);
            app.set_has_more(false);
            app.set_account_profile(crate::accounts::profile::empty_account_profile());
            app.set_selected_media_index(-1);
            {
                let mut data = backend.lock().unwrap_or_else(|e| e.into_inner());
                data.candidates.clear();
                data.json.clear();
                data.profile = None;
                data.next_cursor.clear();
                data.has_more = false;
                data.tweet_count = 0;
                data.history_id.clear();
                data.fetch_json = None;
                data.stored_view = None;
                data.prepared_download = false;
            }

            spawn_extraction(
                ui.clone(),
                options,
                profile,
                backend.clone(),
                history.clone(),
                history_filter.clone(),
                cancel.clone(),
            );
        });
    }

    {
        let cancel = cancel.clone();
        app.on_cancel_operation(move || cancel.store(true, Ordering::Relaxed));
    }

    {
        let ui = ui.clone();
        let backend = backend.clone();
        app.on_export_json(move || {
            let (json, view) = {
                let state = backend.lock().unwrap();
                (state.json.clone(), state.stored_view.clone())
            };
            if json.is_empty() {
                if let Some(app) = ui.upgrade() {
                    let message = "There is no extraction JSON to export yet.";
                    show_toast(&app, message, "error");
                }
                return;
            }
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("fetch-output.json")
                .add_filter("JSON", &["json"])
                .save_file()
            {
                let ui = ui.clone();
                tokio::spawn(async move {
                    let result = tokio::task::spawn_blocking(move || {
                        let json = if let Some(view) = view {
                            view.response(false).map_err(|error| error.to_string())?
                        } else {
                            json
                        };
                        std::fs::write(&path, json).map_err(|error| error.to_string())?;
                        Ok::<_, String>(path)
                    })
                    .await;
                    let message = match result {
                        Ok(Ok(path)) => format!("JSON exported to {}", path.display()),
                        Ok(Err(error)) => format!("Could not export JSON: {error}"),
                        Err(error) => format!("Could not export JSON: {error}"),
                    };
                    let _ = crate::ui::runtime::invoke_from_event_loop(move || {
                        if let Some(app) = ui.upgrade() {
                            let toast_kind = if message.starts_with("Could not") {
                                "error"
                            } else {
                                "info"
                            };
                            show_toast(&app, message.clone(), toast_kind);
                            if toast_kind == "info" {
                                app.set_status(message);
                            }
                        }
                    });
                });
            }
        });
    }
}
