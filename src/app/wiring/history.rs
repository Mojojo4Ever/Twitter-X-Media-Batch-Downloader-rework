use crate::AppWindow;
use crate::accounts::labels as account_labels;
use crate::accounts::search as account_search;
use crate::download::commands as downloads;
use crate::download::conversion as archive_conversion;
use crate::download::integrity as file_integrity;
use crate::download::saved_files;
use crate::history::backup as database_backup;
use crate::history::db as history_db;
use crate::history::view_model as history_ui;

use super::Handles;
use crate::app::notifications::show_toast;
use std::path::Path;

/// Fetch history: loading it, searching it and the features built on it.
///
/// Returns the saved-file monitor, which must live as long as the window.
pub(in crate::app) fn history(
    app: &AppWindow,
    shared: &Handles,
    directory: &Path,
) -> crate::ui::runtime::Timer {
    let Handles {
        ui,
        backend,
        history,
        history_filter,
        cancel,
    } = shared;
    account_labels::initialize();
    account_search::register(app);

    app.set_history_busy(true);

    let saved_file_monitor = saved_files::watch(
        app,
        backend.clone(),
        history.clone(),
        history_filter.clone(),
    );
    history_ui::register(app, history.clone(), history_filter.clone());
    account_labels::register(app, history.clone(), history_filter.clone());
    downloads::register(app, history.clone());
    crate::library::register(
        app,
        backend.clone(),
        history.clone(),
        history_filter.clone(),
        cancel.clone(),
    );
    database_backup::register(
        app,
        directory.to_path_buf(),
        history.clone(),
        backend.clone(),
        history_filter.clone(),
    );
    file_integrity::register(
        app,
        history.clone(),
        backend.clone(),
        history_filter.clone(),
        cancel.clone(),
    );
    archive_conversion::register(
        app,
        history.clone(),
        backend.clone(),
        history_filter.clone(),
        cancel.clone(),
    );
    {
        let ui = app.as_weak();
        let history = history.clone();
        let filter = history_filter.clone();
        tokio::task::spawn_blocking(move || {
            let loaded = history_db::load_summaries();
            let _ = ui.upgrade_in_event_loop(move |app| {
                app.set_history_busy(false);
                match loaded {
                    Ok(entries) => {
                        *history.lock().unwrap() = entries;
                        app.invoke_history_loaded();
                        let entries = history.lock().unwrap();
                        let filter = filter.lock().unwrap();
                        history_ui::refresh(&app, &entries, &filter.0, filter.1);
                    }
                    Err(error) => {
                        show_toast(&app, format!("Could not load history: {error}"), "error")
                    }
                }
            });
        });
    }

    crate::history::open::register(app, history.clone(), backend.clone());

    {
        let ui = ui.clone();
        let history = history.clone();
        app.on_clear_history(move || {
            if ui
                .upgrade()
                .is_some_and(|app| app.get_is_busy() || app.get_history_busy())
            {
                return;
            }
            let mut entries = history.lock().unwrap_or_else(|e| e.into_inner());
            let Some(app) = ui.upgrade() else { return };
            let downloads = app.get_history_show_saved();
            entries.retain(|entry| entry.download.is_some() != downloads);
            history_db::clear_history(downloads);
            if let Some(app) = ui.upgrade() {
                history_ui::refresh(
                    &app,
                    &entries,
                    app.get_history_search_query().as_str(),
                    downloads,
                );
            }
        });
    }

    {
        let ui = ui.clone();
        let history = history.clone();
        let history_filter = history_filter.clone();
        app.on_search_history(move |query, saved_only| {
            let mut filter = history_filter.lock().unwrap_or_else(|e| e.into_inner());
            filter.0 = query.to_string();
            filter.1 = saved_only;
            let entries = history.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(app) = ui.upgrade() {
                history_ui::refresh(&app, &entries, &filter.0, filter.1);
            }
        });
    }
    saved_file_monitor
}
