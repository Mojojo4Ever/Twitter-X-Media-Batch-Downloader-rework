use crate::AppTheme;
use crate::AppWindow;
use crate::I18n;
use crate::RendererSettings;
use crate::app::palette;
use crate::download::gifs as gif_conversion;
use crate::fetch::request as fetch_request;
use crate::i18n;
use crate::platform::paths as data_paths;
use crate::platform::renderer as renderer_preferences;

use crate::app::settings::{image_size_index, video_quality_index};
use crate::config::AppSettings;

/// Shows the saved settings in the window. Runs after the services the
/// settings switch on (such as FFmpeg setup) have registered their handlers.
pub(in crate::app) fn apply_saved_settings(
    app: &AppWindow,
    settings: AppSettings,
) -> Result<(), crate::ui::runtime::PlatformError> {
    {
        let renderer = app.global::<RendererSettings>();
        let backend = if settings.renderer_mode == "gpu" && renderer_preferences::GPU_SUPPORTED {
            "gpu"
        } else {
            "cpu"
        };
        renderer.set_preferred(backend.into());
        renderer.set_active(backend.into());
        renderer.set_gpu_supported(renderer_preferences::GPU_SUPPORTED);
    }
    {
        let app_theme = app.global::<AppTheme>();
        let preset = palette::normalize(&settings.theme_preset);
        app_theme.set_preset(preset.into());
    }
    let theme_mode = settings
        .theme_mode
        .as_deref()
        .unwrap_or(if settings.legacy_dark_mode {
            "dark"
        } else {
            "system"
        });
    app.set_theme_mode(theme_mode.into());
    i18n::apply_language(app, &settings.language_mode);
    app.set_status(i18n::translate(
        &app.global::<I18n>().get_language(),
        "Ready for an X/Twitter URL.",
    ));
    app.set_auth_token(settings.auth_token.clone());
    app.set_saved_auth_token(settings.auth_token);
    app.set_media_type_index(settings.media_type_index.clamp(0, 3));
    // The removed Original mode (2) returned the same posts as Include.
    app.set_retweets_index(settings.retweets_index.clamp(0, 1));
    app.set_no_videos(settings.no_videos);
    if settings.include_photos.is_some()
        || settings.include_videos.is_some()
        || settings.include_gifs.is_some()
    {
        let (photo, video, gif) = fetch_request::media_flags(app);
        app.set_include_photos(settings.include_photos.unwrap_or(photo));
        app.set_include_videos(settings.include_videos.unwrap_or(video));
        app.set_include_gifs(settings.include_gifs.unwrap_or(gif));
        app.set_no_videos(false);
        app.set_media_filters_custom(true);
    }
    app.set_text_tweets(settings.text_tweets);
    app.set_video_quality_index(video_quality_index(&settings.video_quality));
    app.set_image_size_index(image_size_index(&settings.image_size));
    app.set_avatar_size_index(
        ["orig", "400x400", "200x200", "bigger", "normal"]
            .iter()
            .position(|size| *size == settings.avatar_size)
            .unwrap_or(0) as i32,
    );
    app.set_banner_size_index(
        ["orig", "1500x500", "600x200", "300x100"]
            .iter()
            .position(|size| *size == settings.banner_size)
            .unwrap_or(0) as i32,
    );
    let gif_options =
        gif_conversion::Options::from_values(&settings.gif_quality, &settings.gif_resolution);
    app.set_gif_quality_index(gif_options.quality_index());
    app.set_gif_resolution_index(gif_options.resolution_index());
    app.set_convert_gif(settings.convert_gif);
    if settings.convert_gif {
        app.invoke_ensure_ffmpeg();
    }
    app.set_notify_updates(settings.notify_updates);
    app.set_incremental_fetch(settings.incremental_fetch);
    app.set_concurrent_downloads_index(if settings.concurrent_downloads == 0 {
        50
    } else {
        settings.concurrent_downloads.clamp(1, 50) as i32 - 1
    });
    app.set_retry_attempts(settings.retry_attempts.min(5) as i32);
    app.set_results_view(
        if settings.results_view == "list" {
            "list"
        } else {
            "grid"
        }
        .into(),
    );
    app.set_results_sort(settings.results_sort.clamp(0, 2));
    app.set_separate_media_folders(settings.separate_media_folders);
    app.set_embed_metadata(settings.embed_metadata);
    app.set_fetch_timeout_secs(settings.fetch_timeout_secs.clamp(5, 3600) as i32);
    app.set_http_timeout_secs(settings.http_timeout_secs.clamp(5, 3600) as i32);
    app.set_download_speed_kib(settings.download_speed_kib.min(1_048_576) as i32);
    app.set_download_delay_ms(settings.download_delay_ms.min(3_600_000) as i32);
    app.set_download_jitter_ms(settings.download_jitter_ms.min(3_600_000) as i32);
    app.set_fetch_delay_ms(settings.fetch_delay_ms.min(crate::fetch::pacing::MAX_MS) as i32);
    app.set_fetch_jitter_ms(settings.fetch_jitter_ms.min(crate::fetch::pacing::MAX_MS) as i32);
    app.set_rotate_auth_tokens(settings.rotate_auth_tokens);
    let filename_format = if settings.filename_format.trim().is_empty() {
        "{date}_{handle}_{tweet_id}_{index}".to_owned()
    } else {
        settings.filename_format.clone()
    };
    app.set_filename_format(filename_format.clone());
    app.set_filename_preview(crate::download::naming::filename_preview(&filename_format));
    let folder_name_format = if settings.folder_name_format.trim().is_empty() {
        "{handle}".to_owned()
    } else {
        settings.folder_name_format.clone()
    };
    app.set_folder_name_format(folder_name_format.clone());
    app.set_folder_name_preview(crate::download::naming::folder_name_preview(
        &folder_name_format,
    ));
    app.set_output_dir(
        data_paths::output_dir(settings.output_dir.as_deref())
            .map_err(|error| {
                crate::ui::runtime::PlatformError::Other(format!(
                    "Could not prepare the portable Downloads folder: {error}"
                ))
            })?
            .to_string_lossy()
            .into_owned(),
    );
    app.set_app_version(env!("CARGO_PKG_VERSION").into());
    Ok(())
}
