//! The cases that all languages share.

use std::collections::BTreeSet;

use agent_framework_durable::SavedState;
use serde_json::{Value, json};

use crate::state::{COMPLETED, empty, finished, map};

const FIXTURES: [&str; 4] = [
    include_str!("../../data/fixtures/shared-durable-agent-state-1.2-python-shape.json"),
    include_str!("../../data/fixtures/shared-durable-agent-state-2.0-lossless.json"),
    include_str!("../../data/fixtures/shared-durable-agent-state-2.0-pruned.json"),
    include_str!("../../data/fixtures/shared-durable-agent-state-2.0.json"),
];

fn groups() -> Vec<Value> {
    let files = [
        include_str!("../../data/tests/content-metadata-cases.json"),
        include_str!("../../data/tests/validation-cases.json"),
        include_str!("../../data/tests/versioned-envelope-cases.json"),
    ];
    let groups = files.map(|text| serde_json::from_str::<Vec<Value>>(text).unwrap());
    groups.into_iter().flatten().collect()
}

fn fragment(group: &Value) -> &str {
    group["schema"]["$ref"]
        .as_str()
        .unwrap()
        .split_once('#')
        .map_or("", |(_, part)| part)
}

/// Puts the data of a case into a whole state.
fn root(fragment: &str, value: &Value) -> Value {
    let mut raw = empty("2.0.0");
    let data = &mut raw["data"];
    match fragment {
        "" => return value.clone(),
        "/$defs/v2ChatMessage" => {
            data["conversationHistory"] = json!([{"$type": "response", "messages": [value]}]);
        }
        "/$defs/terminalResponse" => {
            raw = finished("succeeded", false, false);
            raw["data"]["terminalResults"]["c"]["response"] = value.clone();
        }
        "/$defs/data/properties/ingestedPositions" => data["ingestedPositions"] = value.clone(),
        "/$defs/usage" => {
            data["conversationHistory"] = json!([{"$type": "response", "usage": value}]);
        }
        "/$defs/data/properties/truncation/properties/evictedMessageCount" => {
            data["truncation"] = json!({
                "evictedMessageCount": value, "firstEvictedAt": COMPLETED, "lastEvictedAt": COMPLETED,
            });
        }
        content => {
            assert!(
                content.to_lowercase().contains("content"),
                "no state for {content}"
            );
            data["conversationHistory"] = json!([
                {"$type": "response", "messages": [{"role": "assistant", "contents": [value]}]},
            ]);
        }
    }
    raw
}

#[test]
fn test_shared_corpus_enumeration_and_exact_versions() {
    let groups = groups();
    let cases = groups
        .iter()
        .map(|group| group["tests"].as_array().unwrap().len());
    assert_eq!(cases.sum::<usize>(), 256);
    let fragments: BTreeSet<_> = groups.iter().map(fragment).collect();
    // Six places in a state and thirteen kinds of content.
    assert_eq!(fragments.len(), 6 + 13);
}

#[test]
fn test_shared_corpus_validator_is_separate_from_legacy_loader() {
    for group in groups() {
        for case in group["tests"].as_array().unwrap() {
            let raw = root(fragment(&group), &case["data"]);
            let name = format!("{}/{}", group["description"], case["description"]);
            if raw["schemaVersion"] != "2.0.0" && case["valid"] == false {
                // An old state may have a count that is null; everything else is refused.
                continue;
            }
            match SavedState::from_json(raw.clone()) {
                Ok(state) => {
                    assert_eq!(case["valid"], true, "{name}");
                    assert_eq!(Value::from(state.json().clone()), raw, "{name}");
                }
                Err(error) => assert_eq!(case["valid"], false, "{name}: {error}"),
            }
        }
    }
}

#[test]
fn test_all_fixtures_validate_but_only_v2_views_promise_lossless_snapshots() {
    for text in FIXTURES {
        let raw: Value = serde_json::from_str(text).unwrap();
        let state = SavedState::from_text(text).unwrap();
        assert_eq!(state.json(), &map(raw.clone()));
        let again = SavedState::from_json(state.json().clone().into()).unwrap();
        assert_eq!(again, state);
        assert_eq!(state.writable().is_ok(), raw["schemaVersion"] == "2.0.0");
    }
}
