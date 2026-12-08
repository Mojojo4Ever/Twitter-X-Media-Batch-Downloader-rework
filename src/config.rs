//! The app settings and the config.json file that keeps them.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::platform::paths::app_data_dir;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    #[serde(default, rename = "dark_mode", skip_serializing)]
    pub legacy_dark_mode: bool,
    pub theme_mode: Option<String>,
    pub theme_preset: String,
    pub language_mode: String,
    pub renderer_mode: String,
    pub auth_token: String,
    pub output_dir: Option<PathBuf>,
    pub auth_token_history: Vec<crate::accounts::tokens::Record>,
    pub auth_token_validation: crate::accounts::tokens::Validation,
    pub media_type_index: i32,
    pub include_photos: Option<bool>,
    pub include_videos: Option<bool>,
    pub include_gifs: Option<bool>,
    pub retweets_index: i32,
    pub no_videos: bool,
    pub text_tweets: bool,
    pub video_quality: String,
    pub image_size: String,
    pub avatar_size: String,
    pub banner_size: String,
    pub convert_gif: bool,
    pub gif_quality: String,
    pub gif_resolution: String,
    pub concurrent_downloads: usize,
    pub retry_attempts: usize,
    pub filename_format: String,
    pub folder_name_format: String,
    pub results_view: String,
    pub results_sort: i32,
    pub separate_media_folders: bool,
    pub embed_metadata: bool,
    pub fetch_timeout_secs: u32,
    pub http_timeout_secs: u32,
    pub download_speed_kib: u32,
    pub download_delay_ms: u32,
    pub download_jitter_ms: u32,
    pub fetch_delay_ms: u32,
    pub fetch_jitter_ms: u32,
    pub rotate_auth_tokens: bool,
    pub proxy_url: String,
    pub notify_updates: bool,
    pub incremental_fetch: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            legacy_dark_mode: false,
            theme_mode: None,
            theme_preset: crate::ui::schemes::DEFAULT.to_owned(),
            language_mode: "system".to_owned(),
            renderer_mode: "gpu".to_owned(),
            auth_token: String::new(),
            output_dir: None,
            auth_token_history: Vec::new(),
            auth_token_validation: Default::default(),
            media_type_index: 0,
            include_photos: None,
            include_videos: None,
            include_gifs: None,
            retweets_index: 0,
            no_videos: false,
            text_tweets: false,
            video_quality: "highest".to_owned(),
            image_size: "original".to_owned(),
            avatar_size: "orig".to_owned(),
            banner_size: "orig".to_owned(),
            convert_gif: false,
            gif_quality: "fast".to_owned(),
            gif_resolution: "original".to_owned(),
            concurrent_downloads: 1,
            retry_attempts: 2,
            filename_format: "{date}_{handle}_{tweet_id}_{index}".to_owned(),
            folder_name_format: "{handle}".to_owned(),
            results_view: "grid".into(),
            results_sort: 0,
            separate_media_folders: false,
            embed_metadata: false,
            fetch_timeout_secs: 330,
            http_timeout_secs: 120,
            download_speed_kib: 0,
            download_delay_ms: 0,
            download_jitter_ms: 0,
            fetch_delay_ms: 0,
            fetch_jitter_ms: 0,
            rotate_auth_tokens: false,
            proxy_url: String::new(),
            notify_updates: true,
            incremental_fetch: true,
        }
    }
}

/// Set when the settings file exists but could not be read or moved aside.
/// Saving is then refused for the rest of the session so the user's file,
/// which may hold their auth tokens, is never replaced by defaults.
static SETTINGS_SAVE_BLOCKED: AtomicBool = AtomicBool::new(false);

/// Loads the settings and returns a message for the user when the saved file
/// could not be used.
pub fn load_settings() -> (AppSettings, Option<String>) {
    let Some(path) = settings_path() else {
        return (AppSettings::default(), None);
    };
    let (settings, problem) = load_settings_from(&path);
    let message = match problem {
        None => None,
        Some(SettingsProblem::Recovered { backup, error }) => {
            crate::platform::logging::error(format!(
                "Settings file could not be parsed ({error}); kept it as {}",
                backup.display()
            ));
            Some(format!(
                "Your settings file was damaged, so defaults are in use. The old file was kept as {}.",
                backup.display()
            ))
        }
        Some(SettingsProblem::Unusable(error)) => {
            SETTINGS_SAVE_BLOCKED.store(true, Ordering::Relaxed);
            crate::platform::logging::error(format!(
                "Settings file could not be used ({error}); settings will not be saved this session"
            ));
            Some(format!(
                "Could not read your settings file ({error}). Defaults are in use and changes will not be saved until the app restarts."
            ))
        }
    };
    (settings, message)
}

#[derive(Debug)]
enum SettingsProblem {
    /// The file did not parse and was renamed to `backup`.
    Recovered { backup: PathBuf, error: String },
    /// The file exists but could not be read, or could not be moved aside.
    Unusable(String),
}

fn load_settings_from(path: &Path) -> (AppSettings, Option<SettingsProblem>) {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (AppSettings::default(), None);
        }
        Err(error) => {
            return (
                AppSettings::default(),
                Some(SettingsProblem::Unusable(error.to_string())),
            );
        }
    };
    let error = match serde_json::from_slice(&data) {
        Ok(settings) => return (settings, None),
        Err(error) => error.to_string(),
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let backup = path.with_extension(format!("json.corrupt-{stamp}"));
    let problem = match fs::rename(path, &backup) {
        Ok(()) => SettingsProblem::Recovered { backup, error },
        Err(rename) => {
            SettingsProblem::Unusable(format!("{error}; could not move it aside: {rename}"))
        }
    };
    (AppSettings::default(), Some(problem))
}

pub fn save_settings(settings: AppSettings) -> bool {
    if SETTINGS_SAVE_BLOCKED.load(Ordering::Relaxed) {
        return false;
    }
    let Some(path) = settings_path() else {
        return false;
    };
    save_settings_to(&path, settings)
}

fn save_settings_to(path: &Path, settings: AppSettings) -> bool {
    let path = path.to_path_buf();
    let Some(parent) = path.parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let Ok(bytes) = serde_json::to_vec_pretty(&settings) else {
        return false;
    };
    let temporary = path.with_extension("json.tmp");
    if fs::write(&temporary, bytes).is_err() {
        return false;
    }

    let backup = path.with_extension(format!(
        "json.{}.bak",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let had_previous = path.exists();
    if had_previous && fs::rename(&path, &backup).is_err() {
        let _ = fs::remove_file(&temporary);
        return false;
    }

    match fs::rename(&temporary, &path) {
        Ok(()) => {
            if had_previous {
                let _ = fs::remove_file(backup);
            }
            true
        }
        Err(_) => {
            if had_previous {
                let _ = fs::rename(backup, &path);
            }
            let _ = fs::remove_file(temporary);
            false
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    app_data_dir().map(|dir| dir.join("config.json"))
}

#[cfg(test)]
mod settings_file_tests {
    use super::*;
    use crate::download::saved_files::tests::Fixture;

    #[test]
    fn a_missing_settings_file_gives_defaults_without_a_problem() {
        let fixture = Fixture::new();
        let (settings, problem) = load_settings_from(&fixture.0.join("config.json"));
        assert!(problem.is_none());
        assert!(settings.auth_token.is_empty());
    }

    #[test]
    fn saved_settings_load_back() {
        let fixture = Fixture::new();
        let path = fixture.0.join("config.json");
        let settings = AppSettings {
            auth_token: "a".repeat(40),
            ..AppSettings::default()
        };
        assert!(save_settings_to(&path, settings));
        let (loaded, problem) = load_settings_from(&path);
        assert!(problem.is_none());
        assert_eq!(loaded.auth_token, "a".repeat(40));
    }

    #[test]
    fn a_damaged_settings_file_is_kept_aside_instead_of_overwritten() {
        let fixture = Fixture::new();
        let path = fixture.0.join("config.json");
        let damaged = br#"{"auth_token": "kept-token", "download_path": "#;
        fs::write(&path, damaged).unwrap();

        let (settings, problem) = load_settings_from(&path);
        assert!(settings.auth_token.is_empty(), "defaults are used");
        let Some(SettingsProblem::Recovered { backup, .. }) = problem else {
            panic!("expected the damaged file to be recovered, got {problem:?}");
        };
        assert!(
            !path.exists(),
            "the damaged file was moved, not left in place"
        );
        assert_eq!(
            fs::read(&backup).unwrap(),
            damaged,
            "its bytes are kept intact"
        );

        // Saving defaults afterwards must not touch the kept copy.
        assert!(save_settings_to(&path, settings));
        assert_eq!(fs::read(&backup).unwrap(), damaged);
    }

    #[test]
    fn a_settings_file_with_wrong_value_types_is_also_kept() {
        let fixture = Fixture::new();
        let path = fixture.0.join("config.json");
        fs::write(&path, br#"{"auth_token": 42}"#).unwrap();
        let (_, problem) = load_settings_from(&path);
        assert!(matches!(problem, Some(SettingsProblem::Recovered { .. })));
    }
}
