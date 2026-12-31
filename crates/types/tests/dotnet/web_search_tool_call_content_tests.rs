//! `Contents/WebSearchToolCallContentTests.cs`. Python has one content for each kind of search.

use agent_framework_types::{Content, ContentKind};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "search_tool_call",
        "call_id": "ws-call1",
        "tool_name": "web_search",
        "arguments": {"queries": ["query one", "query two"]},
    })
}

#[test]
fn serialization_roundtrips() {
    let arguments = saved()["arguments"].as_object().unwrap().clone();
    let call = Content::search_call("ws-call1", "web_search", arguments);
    is_content(call, saved());
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let ContentKind::SearchCall(call) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(call.call_id, "ws-call1");
    assert_eq!(call.tool_name, "web_search");
    let queries = &call.arguments.as_ref().unwrap().to_map()["queries"];
    assert_eq!(queries, &json!(["query one", "query two"]));
}
