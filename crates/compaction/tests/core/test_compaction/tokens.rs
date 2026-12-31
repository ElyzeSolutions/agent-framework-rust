use agent_framework_compaction::{annotate, token_text};
use agent_framework_core::transcript::{CharacterEstimate, MessageList, Tokenizer as _};
use agent_framework_core::types::{Content, Message, ReasoningContent};
use serde_json::{Value, json};

use crate::support::{assistant, counted, mark, model, reasoning, user};

fn tokens(message: Message) -> u64 {
    mark(&counted(vec![message]), 0).token_count.unwrap()
}

fn protected(data: String) -> Content {
    let content = ReasoningContent {
        id: Some("rs_1".to_owned()),
        text: Some(String::new()),
        protected_data: Some(data),
        ..ReasoningContent::default()
    };
    content.into()
}

fn with_answer(reasoning: Content) -> Message {
    model(vec![reasoning, Content::text("final answer")])
}

#[test]
fn test_annotate_message_groups_with_tokenizer_adds_token_counts() {
    let list = counted(vec![user("hello"), assistant("world")]);
    assert!(mark(&list, 0).token_count.is_some());
    assert!(mark(&list, 1).token_count.is_some());
}

#[test]
fn test_annotate_message_groups_token_counts_ignore_protected_data() {
    let with_payload = with_answer(protected("A".repeat(4096)));
    let without_payload = with_answer(reasoning("rs_1", ""));
    assert_eq!(tokens(with_payload), tokens(without_payload));
}

#[test]
fn test_annotate_message_groups_token_counts_ignore_encrypted_content_in_additional_properties() {
    let with_blob = reasoning("rs_1", "").with_property("encrypted_content", "A".repeat(4096));
    assert_eq!(
        tokens(with_answer(with_blob)),
        tokens(with_answer(reasoning("rs_1", "")))
    );
}

#[test]
fn test_annotate_message_groups_token_counts_keep_clear_text_reasoning_details() {
    let clear = "visible reasoning ".repeat(128);
    let details =
        json!([{"type": "reasoning.text", "text": clear, "encrypted_content": "A".repeat(4096)}]);
    let summary = json!([{"type": "reasoning.text", "text": clear}]);

    let with_details = tokens(with_answer(protected(details.to_string())));
    let summary_only = tokens(with_answer(protected(summary.to_string())));
    let bare = tokens(with_answer(reasoning("rs_1", "")));

    // The part that only the service can read does not count. The text that goes back to the model counts.
    assert_eq!(with_details, summary_only);
    assert!(with_details > bare);
}

#[test]
fn test_annotate_token_counts_recomputes_counts_from_stale_serialization_basis() {
    // A count of an older version: it has a value and no basis.
    let mark_of_old_version = json!({
        "id": "g0", "kind": "assistant_text", "index": 0, "has_reasoning": false, "token_count": 1,
    });
    let message =
        assistant(&"final answer ".repeat(64)).with_property("_group", mark_of_old_version);
    let mut list = MessageList::from(vec![message]);

    annotate(&mut list, Some(&CharacterEstimate));

    let mut message = Message::clone(&list.entries()[0].message);
    list.entries()[0]
        .marks
        .write(&mut message.additional_properties);
    let mark = &message.additional_properties["_group"];
    assert_ne!(mark["token_count"], json!(1));
    assert_ne!(mark["token_count"], Value::Null);
    assert_eq!(mark["token_count_basis"], json!(2));
}

#[test]
fn test_serialize_message_preserves_non_ascii_for_token_count() {
    let text = "こんにちは、元気ですか";
    let written = token_text(&user(text));
    // The same text as it would be with escapes for all letters outside of ASCII.
    let escaped: String = written
        .chars()
        .map(|letter| {
            if letter.is_ascii() {
                letter.to_string()
            } else {
                format!("\\u{:04x}", u32::from(letter))
            }
        })
        .collect();

    assert!(written.contains(text));
    assert!(!written.contains("\\u3053"));
    assert!(CharacterEstimate.count(&written) < CharacterEstimate.count(&escaped));
}
