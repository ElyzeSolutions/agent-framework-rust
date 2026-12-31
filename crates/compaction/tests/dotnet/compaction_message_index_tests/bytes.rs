//! How large groups and messages are.

use agent_framework_compaction::{Groups, message_bytes};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{
    Content, ContentKind, ErrorContent, HostedFile, Message, Role, UsageDetails,
};
use serde_json::{Value, json};

use crate::talk::{Words, call, hide, model, result, tool_text};

fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

fn call_with(id: &str, name: &str, arguments: Value) -> Message {
    let Value::Object(arguments) = arguments else {
        panic!("arguments are an object");
    };
    model(Content::function_call(id, name, arguments))
}

/// The messages, the bytes and the tokens of the only group.
fn only_group(messages: Vec<Message>) -> (usize, u64, u64) {
    let mut list = MessageList::from(messages);
    let groups = Groups::of(&mut list, Some(&Words));
    assert_eq!(groups.len(), 1);
    let group = groups.get(0).unwrap();
    (group.messages().count(), group.bytes(), group.tokens())
}

#[test]
fn create_computes_byte_count_utf8() {
    assert_eq!(only_group(vec![Message::user("Hello")]).1, 5);
}

#[test]
fn create_computes_byte_count_multi_byte_chars() {
    assert_eq!(only_group(vec![Message::user("café")]).1, 5);
}

#[test]
fn create_computes_byte_count_multiple_messages_in_group() {
    let (messages, bytes, _) = only_group(vec![call("call1", "fn"), tool_text("OK")]);
    assert_eq!((messages, bytes), (2, 9));
}

#[test]
fn create_non_text_content_has_accurate_counts() {
    let mut list = MessageList::from(vec![call("call1", "get_weather"), tool_text("")]);
    let groups = Groups::of(&mut list, Some(&Words));
    let group = groups.get(0).unwrap();
    assert_eq!((group.messages().count(), group.bytes()), (2, 16));
    // The tokens are those of Python: the JSON text of both messages counts.
    assert!(group.tokens() > 0);
    assert_eq!(group.tokens(), groups.visible_tokens());
}

#[test]
fn total_aggregates_sum_all_groups() {
    let mut list = MessageList::from(vec![Message::user("AAAA"), Message::assistant("BBBB")]);
    let all = Groups::of(&mut list, Some(&Words)).visible_tokens();
    hide(&mut list, 0);
    let groups = Groups::of(&mut list, Some(&Words));
    assert_eq!((groups.len(), groups.messages()), (2, 2));
    assert_eq!((groups.bytes(), groups.tokens()), (8, all));
    assert_eq!((groups.visible_groups(), groups.visible_messages()), (1, 1));
    assert_eq!(groups.visible_bytes(), 4);
    assert!(groups.visible_tokens() < all);
}

#[test]
fn tool_call_group_aggregates_across_messages() {
    let mut list = MessageList::from(vec![call("call1", "fn"), tool_text("OK")]);
    let groups = Groups::of(&mut list, None);
    assert_eq!((groups.len(), groups.messages()), (1, 2));
    let group = groups.get(0).unwrap();
    assert_eq!((group.messages().count(), group.bytes()), (2, 9));
}

#[test]
fn insert_group_computes_byte_and_token_counts() {
    let mut list = MessageList::from(vec![Message::user("Q1")]);
    let mut groups = Groups::of(&mut list, Some(&Words));
    groups.summarize(&[0], "summary", "Hello", "summarized");
    let at_once = groups.visible_tokens();
    assert_eq!(groups.visible_messages(), 1);
    assert!(groups.finish());
    let groups = Groups::of(&mut list, Some(&Words));
    let inserted = groups.visible().next().unwrap();
    assert_eq!(inserted.bytes(), 5);
    assert_eq!(
        (inserted.tokens(), groups.visible_tokens()),
        (at_once, at_once)
    );
    assert!(at_once > 0);
}

#[test]
fn compute_byte_count_handles_text_and_non_text_content() {
    let messages = [Message::user("Hello"), call("c1", "fn")];
    assert_eq!(messages.iter().map(message_bytes).sum::<u64>(), 9);
}

#[test]
fn compute_byte_count_text_content() {
    assert_eq!(message_bytes(&user(vec![Content::text("Hello")])), 5);
}

#[test]
fn compute_byte_count_text_reasoning_content() {
    let mut thought = Content::reasoning("think");
    thought.as_reasoning_mut().unwrap().protected_data = Some("secret".to_owned());
    assert_eq!(message_bytes(&model(thought)), 11);
}

#[test]
fn compute_byte_count_data_content() {
    let mut picture = Content::data([0; 100], "image/png");
    picture.as_media_mut().unwrap().name = Some("pic".to_owned());
    assert_eq!(message_bytes(&user(vec![picture])), 112);
    // Each length has another end in base64.
    for length in 0..7_u8 {
        let data = Content::data(vec![7; usize::from(length)], "a/b");
        assert_eq!(message_bytes(&user(vec![data])), u64::from(length) + 3);
    }
}

#[test]
fn compute_byte_count_uri_content() {
    let picture = Content::uri("https://example.com/image.png", Some("image/png")).unwrap();
    assert_eq!(message_bytes(&user(vec![picture])), 38);
}

#[test]
fn compute_byte_count_function_call_content_with_arguments() {
    let message = call_with("call1", "get_weather", json!({"city": "Seattle"}));
    assert_eq!(message_bytes(&message), 27);
    // The arguments of a model are often a text. It is the same call.
    let text = Content::function_call("call1", "get_weather", r#"{"city": "Seattle"}"#);
    assert_eq!(message_bytes(&model(text)), 27);
}

#[test]
fn compute_byte_count_function_call_content_without_arguments() {
    let mut call = Content::function_call("c1", "fn", "");
    call.as_function_call_mut().unwrap().arguments = None;
    assert_eq!(message_bytes(&model(call)), 4);
}

#[test]
fn compute_byte_count_function_result_content() {
    assert_eq!(message_bytes(&result("call1", "Sunny, 72°F")), 17);
    let mut empty = Content::function_result("call1", "");
    let body = empty.as_function_result_mut().unwrap();
    (body.result, body.items) = (None, None);
    assert_eq!(message_bytes(&Message::tool(vec![empty])), 5);
}

#[test]
fn compute_byte_count_function_call_content_with_null_argument() {
    let message = call_with("call1", "report", json!({"filter": null}));
    assert_eq!(message_bytes(&message), 17);
}

#[test]
fn compute_byte_count_error_content() {
    let error = ErrorContent {
        message: Some("fail".to_owned()),
        error_code: Some("E001".to_owned()),
        ..ErrorContent::default()
    };
    assert_eq!(message_bytes(&model(error.into())), 8);
}

#[test]
fn compute_byte_count_hosted_file_content() {
    let file = HostedFile {
        file_id: "file-abc".to_owned(),
        media_type: Some("text/plain".to_owned()),
        name: Some("readme.txt".to_owned()),
    };
    assert_eq!(message_bytes(&model(file.into())), 28);
}

#[test]
fn compute_byte_count_mixed_content_in_single_message() {
    let picture = Content::data([0; 50], "image/png");
    let message = user(vec![Content::text("Hello"), picture]);
    assert_eq!(message_bytes(&message), 64);
}

#[test]
fn compute_byte_count_empty_contents_returns_zero() {
    assert_eq!(message_bytes(&user(Vec::new())), 0);
}

#[test]
fn compute_byte_count_unknown_content_type_returns_zero() {
    let usage = Content::usage(UsageDetails::default());
    assert!(matches!(usage.kind, ContentKind::Usage(_)));
    assert_eq!(message_bytes(&model(usage)), 0);
}

#[test]
fn create_group_byte_count_includes_all_content_types() {
    let messages = vec![
        call_with("call1", "get_weather", json!({"city": "Seattle"})),
        result("call1", "Sunny"),
    ];
    let (_, bytes, tokens) = only_group(messages);
    assert_eq!(bytes, 37);
    assert!(tokens > 0);
}
