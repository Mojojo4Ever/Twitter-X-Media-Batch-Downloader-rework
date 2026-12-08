use crate::AppTheme;
use crate::AppWindow;
use crate::RendererSettings;
use crate::accounts::tokens as auth_tokens;
use crate::history::db as history_db;
use crate::i18n;
use crate::platform::logging as session_log;
use crate::platform::renderer as renderer_preferences;
use std::sync::atomic::Ordering;

use super::Handles;
use crate::app::settings::settings_from_app;

/// Theme, language, renderer and other settings that are saved when changed.
pub(in crate::app) fn appearance(app: &AppWindow, shared: &Handles) {
    let Handles { ui, cancel, .. } = shared;
    {
        let ui = ui.clone();
        app.on_save_theme_mode(move |mode| {
            if let Some(app) = ui.upgrade() {
                app.set_theme_mode(mode);
                crate::config::save_settings(settings_from_app(&app));
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_save_theme_preset(move |preset| {
            if let Some(app) = ui.upgrade() {
                app.global::<AppTheme>().set_preset(preset);
                crate::config::save_settings(settings_from_app(&app));
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_save_language(move |language| {
            if let Some(app) = ui.upgrade() {
                i18n::apply_language(&app, language.as_str());
                crate::config::save_settings(settings_from_app(&app));
            }
        });
    }

    {
        let ui = ui.clone();
        app.global::<RendererSettings>().on_choose(move |mode| {
            let Some(app) = ui.upgrade() else { return };
            renderer_preferences::choose(&app, mode.as_str(), || {
                crate::config::save_settings(settings_from_app(&app))
            });
        });
    }

    {
        let ui = ui.clone();
        let cancel = cancel.clone();
        app.global::<RendererSettings>().on_restart_now(move || {
            let Some(app) = ui.upgrade() else { return };
            let renderer = app.global::<RendererSettings>();
            if !renderer.get_restart_required()
                || renderer.get_restarting()
                || app.get_is_busy()
                || app.get_ffmpeg_busy()
                || app.get_history_busy()
                || app.get_tool_update_busy()
            {
                return;
            }
            renderer.set_restarting(true);
            history_db::flush();
            match renderer_preferences::launch_restart() {
                Ok(_) => {
                    session_log::info("Restarting application to apply renderer preference.");
                    cancel.store(true, Ordering::Relaxed);
                    if let Err(error) = crate::ui::runtime::quit_event_loop() {
                        session_log::error(format!(
                            "Could not stop the previous app session: {error}"
                        ));
                        renderer.set_restarting(false);
                    }
                }
                Err(error) => {
                    session_log::error(format!("Could not restart application: {error}"));
                    renderer.set_restarting(false);
                    renderer.set_error("Could not restart the app. Please try again.".into());
                }
            }
        });
    }

    {
        let ui = ui.clone();
        app.on_settings_changed(move || {
            if let Some(app) = ui.upgrade() {
                let filename_format = app.get_filename_format().to_string();
                app.set_filename_preview(crate::download::naming::filename_preview(
                    &filename_format,
                ));
                let folder_name_format = app.get_folder_name_format().to_string();
                app.set_folder_name_preview(crate::download::naming::folder_name_preview(
                    &folder_name_format,
                ));
                auth_tokens::set_rotation(app.get_rotate_auth_tokens());
                crate::config::save_settings(settings_from_app(&app));
            }
        });
    }
}
