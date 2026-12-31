//! `Contents/WebSearchToolResultContentTests.cs`. Python has one content for each kind of search.

use agent_framework_types::{Content, ContentKind, SearchResult};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "search_tool_result",
        "call_id": "ws-call1",
        "tool_name": "web_search",
        "items": [{
            "type": "uri",
            "uri": "https://example.com",
            "media_type": "text/html",
            "additional_properties": {"title": "Example"},
        }],
    })
}

#[test]
fn serialization_roundtrips() {
    let link = Content::uri("https://example.com", Some("text/html")).unwrap();
    let result = SearchResult {
        call_id: "ws-call1".to_owned(),
        tool_name: "web_search".to_owned(),
        items: Some(vec![link.with_property("title", "Example")]),
        ..SearchResult::default()
    };
    is_content(result.into(), saved());
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let ContentKind::SearchResult(result) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(result.call_id, "ws-call1");
    let [link] = result.items.as_deref().unwrap() else {
        panic!("one link in {result:?}");
    };
    assert_eq!(link.as_media().unwrap().uri, "https://example.com");
    assert_eq!(link.media_type(), Some("text/html"));
    assert_eq!(link.additional_properties["title"], "Example");
}
