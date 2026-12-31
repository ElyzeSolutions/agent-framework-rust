//! Reasoning and the calls that follow from it go back together, or the request fails before it is sent.

use agent_framework_core::transcript::{Entry, GroupKind, GroupMark, MessageList, Origin};
use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{ChatOptions, ChatRequest};
use serde_json::json;

use super::reasoning::{call, encrypted, plain};
use crate::requests::{Service, assistant, client_of, send, whole};

const REASON: &str = "required reasoning replay data is missing or invalid";

fn without_store(messages: impl Into<MessageList>) -> ChatRequest {
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    whole(ChatRequest::new(messages, options))
}

/// Sends the messages, and checks that nothing went out and that the error has these texts in this order.
fn assert_refused(messages: impl Into<MessageList>, texts: &[&str]) {
    let service = Service::new();
    let error = send(&client_of(&service), without_store(messages)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let mut rest = error.message();
    for text in texts {
        let found = rest.split_once(text);
        rest = found.unwrap_or_else(|| panic!("{text} in {error}")).1;
    }
    assert!(service.requests().is_empty());
}

#[test]
fn test_stateless_reasoning_group_without_encrypted_content_is_rejected_before_transport() {
    let messages = vec![assistant(vec![
        plain("rs_missing", "I need both tools."),
        call("call_one", "first_tool"),
        call("call_two", "second_tool"),
    ])];
    assert_refused(
        messages.clone(),
        &["rs_missing", "call_one", "call_two", REASON],
    );
    assert_refused(messages.clone(), &["encrypted reasoning content"]);
    assert_refused(messages.clone(), &["service-side continuation"]);
    assert_refused(messages, &["atomic compaction"]);
}

#[test]
fn test_stateless_reasoning_id_reused_across_groups_is_rejected_before_transport() {
    let messages = vec![
        assistant(vec![
            plain("rs_reused", "First tool group."),
            call("call_first", "first_tool"),
        ]),
        Message::tool(vec![Content::function_result("call_first", "first result")]),
        Message::user("Start a separate tool group."),
        assistant(vec![
            encrypted("rs_reused", "Second tool group."),
            call("call_second", "second_tool"),
        ]),
        Message::tool(vec![Content::function_result(
            "call_second",
            "second result",
        )]),
    ];
    assert_refused(
        messages,
        &["rs_reused", "call_first", "call_second", REASON],
    );
}

/// A strategy marked both messages as one group and then left out only the first.
#[test]
fn test_partially_compacted_reasoning_group_is_rejected_before_transport() {
    let messages = [
        assistant(vec![encrypted("rs_compacted", "I need a tool.")]),
        assistant(vec![call("call_compacted", "tool")]),
    ];
    let entries = messages.map(|message| {
        let mut entry = Entry::new(message, Origin::Input);
        entry.marks.group = Some(GroupMark::new("group_msg_0", GroupKind::ToolCall, 0, true));
        entry
    });
    let mut list = crate::requests::entries(entries);
    list.entries_mut()[0].marks.exclude("too_long");
    assert_refused(
        list,
        &["group_msg_0", "call_compacted", "atomic compaction"],
    );
}

#[test]
fn test_split_reasoning_group_without_encrypted_content_is_rejected_before_transport() {
    let messages = vec![
        assistant(vec![plain("rs_split", "I need a tool.")]),
        assistant(vec![call("call_split", "tool")]),
    ];
    assert_refused(messages, &["rs_split", "call_split"]);
}

#[test]
fn test_fully_compacted_reasoning_group_continues_with_remaining_messages() {
    let mut list = MessageList::from(vec![
        Message::user("Keep this request."),
        assistant(vec![
            plain("rs_excluded", "Legacy reasoning."),
            call("call_excluded", "tool"),
        ]),
        Message::tool(vec![Content::function_result(
            "call_excluded",
            "Excluded result.",
        )]),
    ]);
    for entry in &mut list.entries_mut()[1..] {
        entry.marks.exclude("too_long");
    }
    let service = Service::new();
    let _ = send(&client_of(&service), without_store(list));
    let text = json!({"type": "input_text", "text": "Keep this request."});
    assert_eq!(
        service.body()["input"],
        json!([{"type": "message", "role": "user", "content": [text]}])
    );
}

#[test]
fn test_stateless_request_rejects_non_replayable_reasoning_bound_mcp_output() {
    let messages = vec![
        Message::user("Search the API specifications."),
        assistant(vec![
            plain("rs_mcp", "Use the hosted MCP server."),
            Content::mcp_call("mcp_search", "api_specs", "search", r#"{"q":"cats"}"#),
        ]),
        Message::tool(vec![Content::mcp_result(
            "mcp_search",
            vec![Content::text("found 10 cats")],
        )]),
    ];
    assert_refused(messages, &["rs_mcp", "mcp_search"]);
}
