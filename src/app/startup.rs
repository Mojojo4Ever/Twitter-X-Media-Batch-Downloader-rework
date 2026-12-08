use super::wiring;
use crate::AppWindow;
use crate::I18n;
use crate::accounts::tokens as auth_tokens;
use crate::app::preferences as settings_reset;
use crate::download::engine as downloader;
use crate::extractor::pool as extractor_pool;
use crate::fetch::batch as batch_fetch;
use crate::fetch::sources as fetch_sources;
use crate::history::db as history_db;
use crate::i18n;
use crate::media::images as remote_images;
use crate::media::preview as preview_player;
use crate::media::results as media_results;
use crate::network::proxy as network_proxy;
use crate::network::timeouts as network_timeouts;
use crate::platform::logging as session_log;
use crate::platform::logs as log_viewer;
use crate::platform::paths as data_paths;
use crate::platform::storage;
use crate::updates::checks as update_checks;
use crate::updates::dependencies as dependency_updates;
use crate::updates::ffmpeg as ffmpeg_setup;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::notifications::show_toast;
pub async fn run() -> Result<(), crate::ui::runtime::PlatformError> {
    let migrate_legacy = std::env::args().any(|argument| argument == "--migrate-portable-data");
    let directory = if migrate_legacy {
        data_paths::migrate_legacy_data()
    } else {
        data_paths::prepare()
    }
    .map_err(|error| {
        crate::ui::runtime::PlatformError::Other(format!(
            "Could not prepare portable app data beside the executable: {error}"
        ))
    })?;
    if migrate_legacy || std::env::args().any(|argument| argument == "--prepare-portable-data") {
        println!("Portable data ready: {}", directory.display());
        return Ok(());
    }
    let _session_log = session_log::initialize(&directory)
        .map_err(|error| {
            eprintln!("Could not initialize session log: {error}");
        })
        .ok();
    i18n::initialize();
    let (settings, settings_problem) = crate::config::load_settings();
    auth_tokens::initialize(&settings);
    let proxy_error = network_proxy::configure(&settings.proxy_url).err();
    network_timeouts::configure(settings.fetch_timeout_secs, settings.http_timeout_secs);
    crate::fetch::pacing::configure(settings.fetch_delay_ms, settings.fetch_jitter_ms);
    auth_tokens::set_rotation(settings.rotate_auth_tokens);
    let app = AppWindow::new().map_err(|error| {
        session_log::error(format!("Could not create app window: {error}"));
        error
    })?;
    media_results::register(&app);
    remote_images::register(&app);
    let _storage_monitor = storage::register(&app);
    ffmpeg_setup::register(&app);
    update_checks::register(&app);
    dependency_updates::register(&app);
    app.set_proxy_url(settings.proxy_url.clone());
    if let Some(error) = proxy_error {
        app.set_proxy_error(error.into());
    }
    if let Some(message) = settings_problem {
        // Queued so the toast and its timer start once the window is running.
        let _ = app
            .as_weak()
            .upgrade_in_event_loop(move |app| show_toast(&app, message, "error"));
    }
    let _log_monitor = log_viewer::register(&app, directory.join("logs"));
    app.set_account_profile(crate::accounts::profile::empty_account_profile());
    app.global::<I18n>().set_language("initializing".into());
    let shared = wiring::Handles {
        ui: app.as_weak(),
        backend: Arc::new(Mutex::new(downloader::BackendState::default())),
        history: Arc::new(Mutex::new(Vec::new())),
        history_filter: Arc::new(Mutex::new((String::new(), false))),
        cancel: Arc::new(AtomicBool::new(false)),
    };
    let preview_player = preview_player::register(&app);
    wiring::general(&app, &shared);
    wiring::downloads(&app, &shared);
    // After ffmpeg_setup::register: restoring "convert GIFs" starts FFmpeg setup.
    wiring::apply_saved_settings(&app, settings)?;
    let _saved_file_monitor = wiring::history(&app, &shared, &directory);
    wiring::extraction(&app, &shared);
    wiring::appearance(&app, &shared);

    let wiring::Handles {
        backend,
        history,
        history_filter,
        cancel,
        ..
    } = &shared;
    auth_tokens::register(&app);

    let _batch_queue_store = batch_fetch::register(
        &app,
        backend.clone(),
        history.clone(),
        history_filter.clone(),
        cancel.clone(),
    );
    fetch_sources::register(&app);
    settings_reset::register(&app);
    update_checks::startup(&app);
    let result = app.run();
    cancel.store(true, Ordering::Relaxed);
    preview_player.shutdown();
    extractor_pool::shutdown().await;
    history_db::flush();
    match &result {
        Ok(()) => session_log::info("Application stopped."),
        Err(error) => session_log::error(format!("Application stopped with an error: {error}")),
    }
    result
}
