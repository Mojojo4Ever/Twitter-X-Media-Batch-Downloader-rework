//! The app settings and the config.json file that keeps them.
mod seal;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
    let mut seal = SEAL.lock().unwrap();
    *seal = crate::platform::vault::system().map(seal::Seal::new);
    let (settings, problem, plaintext) = load_settings_from(&path, seal.as_mut());
    if plaintext && problem.is_none() {
        // Move the tokens out of the file now, not at the next change of a setting.
        save_settings_to(&path, settings.clone(), seal.as_mut());
    }
    let vault = crate::platform::vault::SYSTEM_NAME;
    let message = match problem {
        None => None,
        Some(SettingsProblem::TokensMissing(count)) => {
            crate::platform::logging::error(format!(
                "{count} saved auth_token(s) are missing from {vault}"
            ));
            Some(format!(
                "{count} saved auth_token(s) could not be found in {vault}. Add them again in Settings."
            ))
        }
        Some(SettingsProblem::VaultUnreadable(error)) => {
            SETTINGS_SAVE_BLOCKED.store(true, Ordering::Relaxed);
            crate::platform::logging::error(format!(
                "Could not read auth_tokens from {vault} ({error}); settings will not be saved this session"
            ));
            Some(format!(
                "Could not read your saved auth_tokens from {vault} ({error}). Changes will not be saved until the app restarts."
            ))
        }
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

/// Keeps the tokens of config.json in the system's credential store, when
/// there is one. Set by [`load_settings`].
static SEAL: Mutex<Option<seal::Seal>> = Mutex::new(None);

#[derive(Debug, PartialEq)]
enum SettingsProblem {
    /// The file did not parse and was renamed to `backup`.
    Recovered { backup: PathBuf, error: String },
    /// The file exists but could not be read, or could not be moved aside.
    Unusable(String),
    /// Saved tokens the credential store no longer has; the rest loaded.
    TokensMissing(usize),
    /// The credential store could not be read, so tokens may be missing.
    VaultUnreadable(String),
}

/// Also says whether the file still had tokens in it, to be moved out.
fn load_settings_from(
    path: &Path,
    seal: Option<&mut seal::Seal>,
) -> (AppSettings, Option<SettingsProblem>, bool) {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (AppSettings::default(), None, false);
        }
        Err(error) => {
            return (
                AppSettings::default(),
                Some(SettingsProblem::Unusable(error.to_string())),
                false,
            );
        }
    };
    let parsed = serde_json::from_slice::<serde_json::Value>(&data).and_then(|mut file| {
        let opened = seal.map(|seal| seal.open(&mut file));
        serde_json::from_value::<AppSettings>(file).map(|settings| (settings, opened))
    });
    let error = match parsed {
        Ok((settings, None)) => return (settings, None, false),
        Ok((settings, Some(Ok(opened)))) => {
            let problem =
                (opened.missing > 0).then_some(SettingsProblem::TokensMissing(opened.missing));
            return (settings, problem, opened.plaintext);
        }
        Ok((settings, Some(Err(error)))) => {
            return (
                settings,
                Some(SettingsProblem::VaultUnreadable(error)),
                false,
            );
        }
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
    (AppSettings::default(), Some(problem), false)
}

pub fn save_settings(settings: AppSettings) -> bool {
    if SETTINGS_SAVE_BLOCKED.load(Ordering::Relaxed) {
        return false;
    }
    let Some(path) = settings_path() else {
        return false;
    };
    save_settings_to(&path, settings, SEAL.lock().unwrap().as_mut())
}

/// Saves the settings, with their tokens moved to the credential store when
/// `seal` has one. If the store can't be written, the tokens are saved in the
/// file as before, so they are never lost.
fn save_settings_to(path: &Path, settings: AppSettings, seal: Option<&mut seal::Seal>) -> bool {
    let Ok(file) = serde_json::to_value(&settings) else {
        return false;
    };
    let Some(seal) = seal else {
        return write_file(path, &file);
    };
    let mut sealed = file.clone();
    match seal.close(&mut sealed) {
        Ok(kept) => {
            let written = write_file(path, &sealed);
            if written {
                seal.saved(kept);
            }
            written
        }
        Err(error) => {
            crate::platform::logging::error(format!(
                "Could not save auth_tokens in {} ({error}); keeping them in config.json",
                crate::platform::vault::SYSTEM_NAME
            ));
            write_file(path, &file)
        }
    }
}

fn write_file(path: &Path, file: &serde_json::Value) -> bool {
    let path = path.to_path_buf();
    let Some(parent) = path.parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let Ok(bytes) = serde_json::to_vec_pretty(file) else {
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
        let (settings, problem, _) = load_settings_from(&fixture.0.join("config.json"), None);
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
        assert!(save_settings_to(&path, settings, None));
        let (loaded, problem, _) = load_settings_from(&path, None);
        assert!(problem.is_none());
        assert_eq!(loaded.auth_token, "a".repeat(40));
    }

    #[test]
    fn a_damaged_settings_file_is_kept_aside_instead_of_overwritten() {
        let fixture = Fixture::new();
        let path = fixture.0.join("config.json");
        let damaged = br#"{"auth_token": "kept-token", "download_path": "#;
        fs::write(&path, damaged).unwrap();

        let (settings, problem, _) = load_settings_from(&path, None);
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
        assert!(save_settings_to(&path, settings, None));
        assert_eq!(fs::read(&backup).unwrap(), damaged);
    }

    #[test]
    fn a_settings_file_with_wrong_value_types_is_also_kept() {
        let fixture = Fixture::new();
        let path = fixture.0.join("config.json");
        fs::write(&path, br#"{"auth_token": 42}"#).unwrap();
        let (_, problem, _) = load_settings_from(&path, None);
        assert!(matches!(problem, Some(SettingsProblem::Recovered { .. })));
    }
}

#[cfg(test)]
mod token_vault_tests {
    use super::*;
    use crate::accounts::tokens::{Record, Validation};
    use crate::download::saved_files::tests::Fixture;
    use crate::platform::vault::Memory;
    use std::sync::Arc;

    const ACTIVE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OLD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn with_tokens() -> AppSettings {
        AppSettings {
            auth_token: ACTIVE.into(),
            auth_token_validation: Validation {
                status: "valid".into(),
                username: "someone".into(),
                checked_at: "2026-12-08T00:00:00Z".into(),
            },
            auth_token_history: vec![Record {
                token: OLD.into(),
                saved_at: "2026-12-01T00:00:00Z".into(),
                ..Default::default()
            }],
            proxy_url: "socks5://127.0.0.1:9050".into(),
            ..Default::default()
        }
    }

    fn setup() -> (Fixture, PathBuf, Arc<Memory>, seal::Seal) {
        let fixture = Fixture::new();
        let path = fixture.0.join("config.json");
        let vault = Arc::new(Memory::default());
        let seal = seal::Seal::new(vault.clone());
        (fixture, path, vault, seal)
    }

    fn stored(vault: &Memory) -> Vec<String> {
        let mut tokens = vault
            .secrets
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect::<Vec<_>>();
        tokens.sort();
        tokens
    }

    #[test]
    fn tokens_are_saved_in_the_vault_not_in_the_file() {
        let (_fixture, path, vault, mut seal) = setup();
        assert!(save_settings_to(&path, with_tokens(), Some(&mut seal)));

        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains(ACTIVE) && !text.contains(OLD), "{text}");
        assert!(
            text.contains("someone") && text.contains("socks5"),
            "the rest stays in the file"
        );
        assert_eq!(stored(&vault), [ACTIVE, OLD]);

        // A later session reads them back through a new seal.
        let mut later = seal::Seal::new(vault.clone());
        let (loaded, problem, plaintext) = load_settings_from(&path, Some(&mut later));
        assert_eq!((problem, plaintext), (None, false));
        assert_eq!(loaded.auth_token, ACTIVE);
        assert_eq!(loaded.auth_token_validation.username, "someone");
        assert_eq!(loaded.auth_token_history.len(), 1);
        assert_eq!(loaded.auth_token_history[0].token, OLD);
        assert_eq!(
            loaded.auth_token_history[0].saved_at,
            "2026-12-01T00:00:00Z"
        );
    }

    #[test]
    fn a_file_with_tokens_in_it_still_loads_and_is_sealed_on_save() {
        let (_fixture, path, vault, mut seal) = setup();
        assert!(save_settings_to(&path, with_tokens(), None));
        assert!(fs::read_to_string(&path).unwrap().contains(ACTIVE));

        let (loaded, problem, plaintext) = load_settings_from(&path, Some(&mut seal));
        assert_eq!((problem, plaintext), (None, true));
        assert_eq!(loaded.auth_token, ACTIVE);
        assert!(save_settings_to(&path, loaded, Some(&mut seal)));
        assert!(!fs::read_to_string(&path).unwrap().contains(ACTIVE));
        assert_eq!(stored(&vault), [ACTIVE, OLD]);
    }

    #[test]
    fn removed_tokens_leave_the_vault_once_the_file_is_saved() {
        let (_fixture, path, vault, mut seal) = setup();
        assert!(save_settings_to(&path, with_tokens(), Some(&mut seal)));
        let mut fewer = with_tokens();
        fewer.auth_token_history.clear();
        assert!(save_settings_to(&path, fewer, Some(&mut seal)));
        assert_eq!(stored(&vault), [ACTIVE]);
    }

    #[test]
    fn tokens_stay_in_the_file_when_the_vault_cannot_be_written() {
        let (_fixture, path, vault, mut seal) = setup();
        vault.fail.store(true, Ordering::Relaxed);
        assert!(save_settings_to(&path, with_tokens(), Some(&mut seal)));
        assert!(fs::read_to_string(&path).unwrap().contains(ACTIVE));

        // Once the vault works again, the next save moves them.
        vault.fail.store(false, Ordering::Relaxed);
        let (loaded, _, plaintext) = load_settings_from(&path, Some(&mut seal));
        assert!(plaintext);
        assert!(save_settings_to(&path, loaded, Some(&mut seal)));
        assert!(!fs::read_to_string(&path).unwrap().contains(ACTIVE));
    }

    #[test]
    fn a_token_missing_from_the_vault_is_reported_and_the_rest_load() {
        let (_fixture, path, vault, mut seal) = setup();
        assert!(save_settings_to(&path, with_tokens(), Some(&mut seal)));
        vault
            .secrets
            .lock()
            .unwrap()
            .retain(|_, token| token != OLD);

        let (loaded, problem, _) = load_settings_from(&path, Some(&mut seal));
        assert_eq!(problem, Some(SettingsProblem::TokensMissing(1)));
        assert_eq!(loaded.auth_token, ACTIVE);
        assert!(loaded.auth_token_history.is_empty());
    }

    #[test]
    fn an_unreadable_vault_is_reported_and_the_file_is_kept() {
        let (_fixture, path, vault, mut seal) = setup();
        assert!(save_settings_to(&path, with_tokens(), Some(&mut seal)));
        let before = fs::read(&path).unwrap();
        vault.fail.store(true, Ordering::Relaxed);

        let (_, problem, _) = load_settings_from(&path, Some(&mut seal));
        assert!(matches!(problem, Some(SettingsProblem::VaultUnreadable(_))));
        assert_eq!(fs::read(&path).unwrap(), before);
        vault.fail.store(false, Ordering::Relaxed);
        assert_eq!(stored(&vault), [ACTIVE, OLD], "nothing was removed");
    }

    #[test]
    fn two_settings_files_keep_separate_tokens() {
        let (fixture, path, vault, mut first) = setup();
        let other = fixture.0.join("other.json");
        let mut second = seal::Seal::new(vault.clone());
        assert!(save_settings_to(&path, with_tokens(), Some(&mut first)));
        assert!(save_settings_to(&other, with_tokens(), Some(&mut second)));
        assert_eq!(vault.secrets.lock().unwrap().len(), 4);

        // Removing every token from one leaves the other's in place.
        assert!(save_settings_to(
            &path,
            AppSettings::default(),
            Some(&mut first)
        ));
        let mut again = seal::Seal::new(vault.clone());
        let (loaded, problem, _) = load_settings_from(&other, Some(&mut again));
        assert_eq!(problem, None);
        assert_eq!(loaded.auth_token, ACTIVE);
    }
}
