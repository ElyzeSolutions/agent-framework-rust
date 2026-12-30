//! Chunks of function calls in a stream.

use agent_framework_types::{
    Arguments, ChatResponse, ChatResponseUpdate, Content, FunctionCall, UsageDetails,
};

use super::calls;

fn update(call_id: &str, name: &str, arguments: &str) -> ChatResponseUpdate {
    ChatResponseUpdate::new(vec![Content::function_call(call_id, name, arguments)])
}

fn in_message(mut update: ChatResponseUpdate) -> ChatResponseUpdate {
    update.message_id = Some("m".to_owned());
    update
}

fn text(call: &FunctionCall) -> &str {
    let Some(Arguments::Text(text)) = &call.arguments else {
        panic!("no text: {call:?}");
    };
    text
}

#[test]
fn test_function_call_merge_in_process_update_and_usage_aggregation() {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 1)
        .with(UsageDetails::OUTPUT, 2);
    let response = ChatResponse::from_updates([
        in_message(update("c1", "f", "{")),
        in_message(update("c1", "f", "}")),
        ChatResponseUpdate::new(vec![Content::usage(usage.clone())]),
    ])
    .unwrap();

    assert_eq!(response.messages.len(), 1);
    let calls = calls(&response.messages[0].contents);
    assert_eq!(calls.len(), 1);
    assert_eq!(text(calls[0]), "{}");
    assert_eq!(response.usage_details, Some(usage));
}

#[test]
fn test_function_call_incompatible_ids_are_not_merged() {
    let updates = [
        in_message(update("a", "f", "x")),
        in_message(update("b", "f", "y")),
    ];
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(calls(&response.messages[0].contents).len(), 2);
}

#[test]
fn test_function_call_interleaved_parallel_streaming_merges_by_call_id() {
    let response = ChatResponse::from_updates([
        update("call_1", "get_weather", ""),
        update("call_2", "get_time", ""),
        update("call_1", "get_weather", r#"{"location":"#),
        update("call_2", "get_time", r#"{"timezone":"#),
        update("call_1", "get_weather", r#""NYC"}"#),
        update("call_2", "get_time", r#""EST"}"#),
    ])
    .unwrap();

    assert_eq!(response.messages.len(), 1);
    let calls = calls(&response.messages[0].contents);
    let found: Vec<_> = calls
        .iter()
        .map(|call| (call.call_id.as_str(), text(call)))
        .collect();
    assert_eq!(
        found,
        [
            ("call_1", r#"{"location":"NYC"}"#),
            ("call_2", r#"{"timezone":"EST"}"#)
        ]
    );
}

#[test]
fn test_function_call_merge_falls_back_to_trailing_item_without_call_id() {
    let updates = [update("call_1", "f", "{"), update("", "", "}")];
    let response = ChatResponse::from_updates(updates).unwrap();
    let calls = calls(&response.messages[0].contents);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].call_id, "call_1");
    assert_eq!(calls[0].name, "f");
    assert_eq!(text(calls[0]), "{}");
}

#[test]
fn test_function_call_reused_call_id_does_not_absorb_untagged_chunk() {
    let tagged = FunctionCall {
        id: Some("af-call-1".to_owned()),
        ..FunctionCall::new("call_1", "get_weather", "{}")
    };
    let response = ChatResponse::from_updates([
        ChatResponseUpdate::new(vec![tagged.into()]),
        // No id and a `call_id` that was there before: another call, not the rest of the first one.
        update("call_1", "get_time", "{}"),
    ])
    .unwrap();

    let calls = calls(&response.messages[0].contents);
    let found: Vec<_> = calls
        .iter()
        .map(|call| (call.name.as_str(), text(call)))
        .collect();
    assert_eq!(found, [("get_weather", "{}"), ("get_time", "{}")]);
}

#[test]
fn test_function_call_tagged_chunk_does_not_absorb_into_untagged_trailing_call() {
    let updates = [update("", "a", "partial-a"), update("call_new", "b", "{}")];
    let response = ChatResponse::from_updates(updates).unwrap();
    let calls = calls(&response.messages[0].contents);
    let found: Vec<_> = calls
        .iter()
        .map(|call| (call.call_id.as_str(), text(call)))
        .collect();
    assert_eq!(found, [("", "partial-a"), ("call_new", "{}")]);
}
