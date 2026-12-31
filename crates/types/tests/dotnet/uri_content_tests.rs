//! `Contents/UriContentTests.cs`

use agent_framework_types::Content;
use serde_json::json;

use crate::support::is_saved;

#[test]
fn serialize_matches_expected_json() {
    let content = Content::uri("http://localhost/something", Some("image/png")).unwrap();
    let saved = json!({
        "type": "uri",
        "uri": "http://localhost/something",
        "media_type": "image/png",
        "additional_properties": {},
    });
    is_saved(&content, &saved);
}
