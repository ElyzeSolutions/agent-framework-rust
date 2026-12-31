//! The list of skills.

use serde_json::json;

use super::support::{INDEX, index, names, server, skill_entry, skills, text};
use crate::support::record::Recorder;

#[tokio::test]
async fn test_parses_valid_index() {
    let fake = server([(INDEX, index(json!([skill_entry()])))]);
    assert_eq!(names(&skills(&fake).await), ["unit-converter"]);
}

#[tokio::test]
async fn test_parses_empty_skills_array() {
    let (recorder, _guard) = Recorder::start();
    let fake = server([(INDEX, text(r#"{"$schema": "test", "skills": []}"#))]);
    assert!(skills(&fake).await.is_empty());
    assert!(recorder.warnings().is_empty());
}

#[tokio::test]
async fn test_parses_missing_skills_key() {
    let (recorder, _guard) = Recorder::start();
    let fake = server([(INDEX, text(r#"{"$schema": "test"}"#))]);
    assert!(skills(&fake).await.is_empty());
    assert!(recorder.warnings().is_empty());
}

#[tokio::test]
async fn test_raises_on_non_object() {
    let (recorder, _guard) = Recorder::start();
    assert!(skills(&server([(INDEX, text("[]"))])).await.is_empty());
    let warnings = recorder.warnings();
    assert!(
        warnings[0].contains("must be a JSON object"),
        "{warnings:?}"
    );
}

#[tokio::test]
async fn test_raises_on_invalid_json() {
    let (recorder, _guard) = Recorder::start();
    let fake = server([(INDEX, text("not json"))]);
    assert!(skills(&fake).await.is_empty());
    let warnings = recorder.warnings();
    assert!(warnings[0].contains("Failed to parse"), "{warnings:?}");
}

#[tokio::test]
async fn test_skips_non_dict_entries() {
    let fake = server([(INDEX, index(json!(["not-a-dict", skill_entry()])))]);
    assert_eq!(names(&skills(&fake).await), ["unit-converter"]);
}
