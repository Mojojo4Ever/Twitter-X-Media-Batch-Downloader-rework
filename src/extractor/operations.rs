//! X's GraphQL operations and the query IDs they are requested with.
//!
//! X changes query IDs when it ships a new web client, and an old ID then
//! answers 404. The IDs built into the app are only a starting point: when a
//! request gets a 404, the session reads the current IDs from X's web bundle
//! (see [`parse`]) and saves them, so later sessions start with IDs that work.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Operation {
    UserByScreenName,
    UserByRestId,
    UserTweets,
    UserMedia,
    UserTweetsAndReplies,
    Likes,
    Bookmarks,
    SearchTimeline,
}

impl Operation {
    pub const ALL: [Self; 8] = [
        Self::UserByScreenName,
        Self::UserByRestId,
        Self::UserTweets,
        Self::UserMedia,
        Self::UserTweetsAndReplies,
        Self::Likes,
        Self::Bookmarks,
        Self::SearchTimeline,
    ];

    /// The operation name X uses in request paths and in its web bundle.
    pub fn name(self) -> &'static str {
        match self {
            Self::UserByScreenName => "UserByScreenName",
            Self::UserByRestId => "UserByRestId",
            Self::UserTweets => "UserTweets",
            Self::UserMedia => "UserMedia",
            Self::UserTweetsAndReplies => "UserTweetsAndReplies",
            Self::Likes => "Likes",
            Self::Bookmarks => "Bookmarks",
            Self::SearchTimeline => "SearchTimeline",
        }
    }

    /// The query ID shipped with the app, used until X's bundle says otherwise.
    fn built_in_id(self) -> &'static str {
        match self {
            Self::UserByScreenName => "ck5KkZ8t5cOmoLssopN99Q",
            Self::UserByRestId => "8r5oa_2vD0WkhIAOkY4TTA",
            Self::UserTweets => "E8Wq-_jFSaU7hxVcuOPR9g",
            Self::UserMedia => "jCRhbOzdgOHp6u9H4g2tEg",
            Self::UserTweetsAndReplies => "-O3QOHrVn1aOm_cF5wyTCQ",
            Self::Likes => "TGEKkJG_meudeaFcqaxM-Q",
            Self::Bookmarks => "pLtjrO4ubNh996M_Cubwsg",
            Self::SearchTimeline => "uGB-gNd5HE4TkpO70OcFNw",
        }
    }
}

/// An operation as X's web bundle describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Discovered {
    pub id: String,
    /// Feature switches the operation expects; missing ones are sent as false.
    pub features: Vec<String>,
    /// Field toggles the operation expects; missing ones are sent as false.
    pub toggles: Vec<String>,
}

/// The query ID to use for each operation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    discovered: HashMap<String, Discovered>,
}

impl Catalog {
    pub fn id(&self, operation: Operation) -> &str {
        self.discovered
            .get(operation.name())
            .map_or(operation.built_in_id(), |found| found.id.as_str())
    }

    pub fn path(&self, operation: Operation) -> String {
        format!("/graphql/{}/{}", self.id(operation), operation.name())
    }

    /// Adds the features and toggles the bundle lists for `operation` that
    /// the request does not set yet, as false. Values already set are kept.
    pub fn complete(&self, operation: Operation, features: &mut Value, toggles: &mut Value) {
        let Some(found) = self.discovered.get(operation.name()) else {
            return;
        };
        for (names, target) in [(&found.features, features), (&found.toggles, toggles)] {
            if let Some(map) = target.as_object_mut() {
                for name in names {
                    map.entry(name.clone()).or_insert(false.into());
                }
            }
        }
    }

    /// Takes in what a newer bundle found. Operations it did not mention keep
    /// their current IDs.
    pub fn merge(&mut self, newer: Catalog) {
        self.discovered.extend(newer.discovered);
    }

    pub fn is_empty(&self) -> bool {
        self.discovered.is_empty()
    }
}

/// Reads the operations the app uses from X's main web bundle.
pub fn parse(script: &str) -> Catalog {
    let mut catalog = Catalog::default();
    for operation in Operation::ALL {
        if let Some(found) = parse_one(script, operation.name()) {
            catalog.discovered.insert(operation.name().into(), found);
        }
    }
    catalog
}

fn parse_one(script: &str, name: &str) -> Option<Discovered> {
    let pattern = regex::Regex::new(&format!(
        r#"queryId\s*:\s*"([A-Za-z0-9_-]{{10,80}})"\s*,\s*operationName\s*:\s*"{name}""#
    ))
    .unwrap();
    let captures = pattern.captures(script)?;
    let start = captures.get(0).unwrap().end();
    let end = script[start..]
        .char_indices()
        .nth(4096)
        .map_or(script.len(), |(offset, _)| start + offset);
    let record = script[start..end].split("}}").next().unwrap_or_default();
    let list = |key: &str| -> Vec<String> {
        regex::Regex::new(&format!(r"{key}\s*:\s*(\[[^\]]*\])"))
            .unwrap()
            .captures(record)
            .and_then(|value| serde_json::from_str(&value[1]).ok())
            .unwrap_or_default()
    };
    Some(Discovered {
        id: captures[1].into(),
        features: list("featureSwitches"),
        toggles: list("fieldToggles"),
    })
}

const CACHE_VERSION: u32 = 1;
const CACHE_LIMIT: u64 = 256 * 1024;

#[derive(Serialize, Deserialize)]
struct Cache {
    version: u32,
    /// IDs found by another app version are not reused: a newer app may ship
    /// newer built-in IDs than the ones it found.
    app_version: String,
    operations: HashMap<String, Discovered>,
}

fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join("xtractor-operations.json")
}

/// The operations saved by an earlier session, or the built-in ones.
pub fn load(data_dir: &Path) -> Catalog {
    let path = cache_path(data_dir);
    let cache = std::fs::metadata(&path)
        .ok()
        .filter(|metadata| metadata.len() <= CACHE_LIMIT)
        .and_then(|_| std::fs::read(&path).ok())
        .and_then(|bytes| serde_json::from_slice::<Cache>(&bytes).ok())
        .filter(|cache| {
            cache.version == CACHE_VERSION && cache.app_version == env!("CARGO_PKG_VERSION")
        });
    let id = regex::Regex::new(r"^[A-Za-z0-9_-]{10,80}$").unwrap();
    let mut catalog = Catalog::default();
    for (name, found) in cache.map(|cache| cache.operations).unwrap_or_default() {
        if Operation::ALL.iter().any(|known| known.name() == name) && id.is_match(&found.id) {
            catalog.discovered.insert(name, found);
        }
    }
    catalog
}

/// Saves what was discovered. Failing to save only costs a rediscovery later.
pub fn save(data_dir: &Path, catalog: &Catalog) {
    let cache = Cache {
        version: CACHE_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        operations: catalog.discovered.clone(),
    };
    let Ok(bytes) = serde_json::to_vec_pretty(&cache) else {
        return;
    };
    let path = cache_path(data_dir);
    let _ = std::fs::create_dir_all(data_dir);
    let temporary = path.with_extension(format!("{}.tmp", rand::random::<u64>()));
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
    {
        let written = file.write_all(&bytes).and_then(|_| file.sync_all()).is_ok();
        drop(file);
        if written {
            let _ = std::fs::rename(&temporary, &path);
        }
        let _ = std::fs::remove_file(&temporary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BUNDLE: &str = r#"e.exports={queryId:"NewTweets_1234567",operationName:"UserTweets",operationType:"query",metadata:{featureSwitches:["new_feature","responsive_web_graphql_timeline_navigation_enabled"],fieldToggles:["withArticlePlainText","withNewToggle"]}}},
        e.exports={queryId:"NewSearch_7654321",operationName:"SearchTimeline",operationType:"query",metadata:{featureSwitches:[],fieldToggles:[]}}},
        e.exports={queryId:"Unrelated_0000000",operationName:"HomeTimeline",operationType:"query",metadata:{featureSwitches:["x"],fieldToggles:[]}}}"#;

    #[test]
    fn built_in_ids_are_used_until_something_is_discovered() {
        let catalog = Catalog::default();
        assert_eq!(
            catalog.path(Operation::UserTweets),
            "/graphql/E8Wq-_jFSaU7hxVcuOPR9g/UserTweets"
        );
        assert_eq!(
            catalog.path(Operation::SearchTimeline),
            "/graphql/uGB-gNd5HE4TkpO70OcFNw/SearchTimeline"
        );
    }

    #[test]
    fn the_bundle_gives_ids_features_and_toggles_for_known_operations_only() {
        let catalog = parse(BUNDLE);
        assert_eq!(catalog.id(Operation::UserTweets), "NewTweets_1234567");
        assert_eq!(catalog.id(Operation::SearchTimeline), "NewSearch_7654321");
        assert_eq!(catalog.id(Operation::UserMedia), "jCRhbOzdgOHp6u9H4g2tEg");
        assert_eq!(catalog.discovered.len(), 2, "HomeTimeline is not used");

        let mut features = json!({"responsive_web_graphql_timeline_navigation_enabled": true});
        let mut toggles = json!({"withArticlePlainText": true});
        catalog.complete(Operation::UserTweets, &mut features, &mut toggles);
        assert_eq!(
            features,
            json!({"responsive_web_graphql_timeline_navigation_enabled": true, "new_feature": false})
        );
        assert_eq!(
            toggles,
            json!({"withArticlePlainText": true, "withNewToggle": false})
        );
    }

    #[test]
    fn merging_keeps_operations_the_newer_bundle_did_not_mention() {
        let mut catalog = parse(BUNDLE);
        catalog.merge(parse(
            r#"{queryId:"NewerTweets_99999",operationName:"UserTweets",metadata:{}}}"#,
        ));
        assert_eq!(catalog.id(Operation::UserTweets), "NewerTweets_99999");
        assert_eq!(catalog.id(Operation::SearchTimeline), "NewSearch_7654321");
    }

    #[test]
    fn saved_operations_are_reused_only_by_the_same_app_version() {
        let directory = crate::download::saved_files::tests::Fixture::new();
        assert!(load(directory.0.as_path()).is_empty());
        save(directory.0.as_path(), &parse(BUNDLE));
        assert_eq!(load(directory.0.as_path()), parse(BUNDLE));

        let path = cache_path(directory.0.as_path());
        let mut cache: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        cache["app_version"] = "0.0.1".into();
        std::fs::write(&path, cache.to_string()).unwrap();
        assert!(load(directory.0.as_path()).is_empty());

        std::fs::write(&path, b"{not json").unwrap();
        assert!(load(directory.0.as_path()).is_empty());
    }

    #[test]
    fn saved_ids_that_could_not_come_from_x_are_ignored() {
        let directory = crate::download::saved_files::tests::Fixture::new();
        let cache = json!({
            "version": CACHE_VERSION,
            "app_version": env!("CARGO_PKG_VERSION"),
            "operations": {
                "UserTweets": {"id": "../../evil?x=", "features": [], "toggles": []},
                "Unknown": {"id": "ValidLooking_123", "features": [], "toggles": []},
                "UserMedia": {"id": "Media_123456789", "features": [], "toggles": []}
            }
        });
        std::fs::write(cache_path(directory.0.as_path()), cache.to_string()).unwrap();
        let catalog = load(directory.0.as_path());
        assert_eq!(catalog.id(Operation::UserTweets), "E8Wq-_jFSaU7hxVcuOPR9g");
        assert_eq!(catalog.id(Operation::UserMedia), "Media_123456789");
        assert_eq!(catalog.discovered.len(), 1);
    }
}
