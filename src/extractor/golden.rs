//! Golden tests for the X response parser: realistic X GraphQL responses in
//! `fixtures/`, and what the parser makes of them in `fixtures/*.expected.json`.
//! The expected files were recorded from the parser before it used typed
//! responses, so they also pin that its output, which history keeps, is unchanged.
//!
//! To re-record after an intended change: `UPDATE_GOLDEN=1 cargo test golden`,
//! then review the diff of the expected files.

use super::parse;
use serde_json::{Value, json};
use std::path::PathBuf;

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/extractor/fixtures")
        .join(name);
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

fn check(name: &str, actual: Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/extractor/fixtures")
        .join(format!("{name}.expected.json"));
    let text = serde_json::to_string_pretty(&actual).unwrap() + "\n";
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "{} is missing; record it with UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert_eq!(
        actual,
        serde_json::from_str::<Value>(&expected).unwrap(),
        "{name} differs from {}",
        path.display()
    );
}

fn outcome<T: serde::Serialize>(result: super::error::Result<T>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => {
            json!({ "error": { "kind": format!("{:?}", error.kind), "message": error.message } })
        }
    }
}

#[test]
fn golden_account() {
    let body = fixture("user.json");
    let user = parse::tests::user(&body["data"]["user"]["result"]);
    check(
        "account",
        json!({
            "profile": outcome(parse::profile(&body)),
            "search": outcome(parse::tests::account(&user, true)),
        }),
    );
    assert_eq!(parse::profile_id(&body), "783214");
}

#[test]
fn golden_account_edge_cases() {
    let users = fixture("users_edge.json");
    let mut output = serde_json::Map::new();
    for (name, user) in users.as_object().unwrap() {
        let user = parse::tests::user(user);
        output.insert(
            format!("{name}/profile"),
            outcome(parse::tests::account(&user, false)),
        );
        output.insert(
            format!("{name}/search"),
            outcome(parse::tests::account(&user, true)),
        );
    }
    output.insert(
        "null".into(),
        outcome(parse::profile(&json!({"data": {"user": {"result": null}}}))),
    );
    check("account_edge_cases", Value::Object(output));
}

#[test]
fn golden_timeline() {
    check(
        "timeline",
        outcome(parse::timeline(&fixture("timeline.json"))),
    );
}

#[test]
fn golden_timeline_variants() {
    let bodies = fixture("timeline_variants.json");
    let mut output = serde_json::Map::new();
    for (name, body) in bodies.as_object().unwrap() {
        output.insert(name.clone(), outcome(parse::timeline(body)));
    }
    check("timeline_variants", Value::Object(output));
}

#[test]
fn golden_search_accounts() {
    let body = fixture("search_people.json");
    check(
        "search_people",
        json!({
            "people": outcome(parse::search_accounts(&body)),
            "missing": outcome(parse::search_accounts(&json!({"data": {}}))),
        }),
    );
}

#[test]
fn golden_errors() {
    let bodies = fixture("errors.json");
    let mut output = serde_json::Map::new();
    for (name, body) in bodies.as_object().unwrap() {
        let classified = super::session::classify_errors(body)
            .map(|(kind, message)| json!({ "kind": format!("{kind:?}"), "message": message }));
        output.insert(name.clone(), json!(classified));
    }
    check("errors", Value::Object(output));
}
