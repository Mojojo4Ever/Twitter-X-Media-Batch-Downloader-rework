use crate::AppWindow;
use crate::download::engine as downloader;
use crate::download::policy as download_policy;
use crate::network::timeouts as network_timeouts;
use std::path::PathBuf;

use super::Handles;
use crate::app::notifications::{dismiss_toast, show_toast};
use crate::app::settings::settings_from_app;
use copypasta::{ClipboardContext, ClipboardProvider};

/// Clipboard, links, folders and the network limit settings.
pub(in crate::app) fn general(app: &AppWindow, shared: &Handles) {
    let Handles { ui, .. } = shared;
    {
        let ui = app.as_weak();
        app.on_copy_address(move |address| {
            if let Some(app) = ui.upgrade() {
                match ClipboardContext::new()
                    .and_then(|mut clipboard| clipboard.set_contents(address.to_string()))
                {
                    Ok(()) => show_toast(&app, "Wallet address copied.", "info"),
                    Err(_) => show_toast(&app, "Could not copy wallet address.", "error"),
                }
            }
        });
    }
    {
        let ui = app.as_weak();
        app.on_copy_error(move || {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let error = app.get_last_error();
            if error.is_empty() {
                return;
            }
            let copied = ClipboardContext::new()
                .and_then(|mut clipboard| clipboard.set_contents(error.to_string()))
                .is_ok();
            show_toast(
                &app,
                if copied {
                    "Error details copied."
                } else {
                    "Could not copy error details."
                },
                "info",
            );
        });
        let ui = app.as_weak();
        app.on_open_logs(move || {
            let Some(app) = ui.upgrade() else {
                return;
            };
            let Some(path) = downloader::app_data_dir().map(|directory| directory.join("logs"))
            else {
                return;
            };
            if std::fs::create_dir_all(&path).is_err() || open::that(&path).is_err() {
                show_toast(&app, "Could not open the logs folder.", "error");
            }
        });
    }
    {
        let ui = app.as_weak();
        app.on_apply_download_limits(move |speed, delay, jitter| {
            let Some(app) = ui.upgrade() else {
                return false;
            };
            if app.get_is_busy() {
                return false;
            }
            let (speed, delay, jitter) =
                match download_policy::parse_limits(&speed, &delay, &jitter) {
                    Ok(values) => values,
                    Err(error) => {
                        app.set_download_limits_error(error.into());
                        return false;
                    }
                };
            app.set_download_speed_kib(speed as i32);
            app.set_download_delay_ms(delay as i32);
            app.set_download_jitter_ms(jitter as i32);
            app.set_download_limits_error("".into());
            app.invoke_settings_changed();
            true
        });
    }
    {
        let ui = app.as_weak();
        app.on_apply_fetch_pacing(move |delay, jitter| {
            ui.upgrade()
                .is_some_and(|app| crate::fetch::pacing::apply(&app, &delay, &jitter))
        });
    }
    {
        let ui = app.as_weak();
        app.on_apply_timeouts(move |fetch, http| {
            let Some(app) = ui.upgrade() else {
                return false;
            };
            if app.get_is_busy() {
                return false;
            }
            match network_timeouts::parse(&fetch, &http) {
                Ok((fetch, http)) => {
                    network_timeouts::configure(fetch, http);
                    app.set_fetch_timeout_secs(fetch as i32);
                    app.set_http_timeout_secs(http as i32);
                    app.set_timeout_error("".into());
                    app.invoke_settings_changed();
                    true
                }
                Err(error) => {
                    app.set_timeout_error(error.into());
                    false
                }
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_dismiss_toast(move || {
            if let Some(app) = ui.upgrade() {
                dismiss_toast(&app);
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_paste_from_clipboard(move || {
            let Some(app) = ui.upgrade() else { return };
            let clipboard_text =
                ClipboardContext::new().and_then(|mut clipboard| clipboard.get_contents());
            let text = match clipboard_text {
                Ok(text) if !text.trim().is_empty() => text.trim().to_owned(),
                Ok(_) => {
                    show_toast(&app, "Clipboard is empty.", "info");
                    return;
                }
                Err(_) => {
                    show_toast(&app, "Could not read the clipboard.", "error");
                    return;
                }
            };
            app.set_source_url(text);
            app.invoke_start_extraction();
        });
    }

    {
        let ui = ui.clone();
        app.on_open_link(move |url| {
            if let Err(error) = open::that(url.as_str())
                && let Some(app) = ui.upgrade()
            {
                let message = format!("Could not open media: {error}");
                show_toast(&app, message, "error");
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_open_post(move |url| {
            if let Err(error) = open::that(url.as_str())
                && let Some(app) = ui.upgrade()
            {
                let message = format!("Could not open post: {error}");
                show_toast(&app, message, "error");
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_browse_output_folder(move || {
            let initial = ui
                .upgrade()
                .map(|app| PathBuf::from(app.get_output_dir().as_str()))
                .filter(|path| path.is_dir());
            let mut dialog = rfd::FileDialog::new();
            if let Some(initial) = initial {
                dialog = dialog.set_directory(initial);
            }
            if let Some(path) = dialog.pick_folder()
                && let Some(app) = ui.upgrade()
            {
                app.set_output_dir(path.to_string_lossy().into_owned());
                crate::config::save_settings(settings_from_app(&app));
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_open_output_folder(move || {
            let Some(app) = ui.upgrade() else { return };
            let path = PathBuf::from(app.get_output_dir().as_str());
            if let Err(error) = open::that(&path) {
                let message = format!("Could not open output folder: {error}");
                show_toast(&app, message, "error");
            }
        });
    }
}
