//! Texts that become one text.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, Annotation, ChatResponse, ChatResponseUpdate, Content,
    MergeMode, get_property, merge_properties, with_property,
};
use serde_json::{Value, json};

use super::{add, map, raw_texts, replacing, texts, with_properties, with_raw};

/// The contents of the only message after a stream of these contents.
fn joined(contents: Vec<Content>) -> Vec<Content> {
    let updates = contents.into_iter().map(|content| AgentResponseUpdate {
        contents: vec![content],
        ..AgentResponseUpdate::text_part("")
    });
    let mut response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages.len(), 1);
    response.messages.remove(0).contents
}

#[test]
fn test_agent_response_from_updates_preserves_refusal_marker() {
    let marker = json!({"model_output_kind": "refusal"});
    let parts = ["I cannot ", "help."].map(|text| with_properties(Content::text(text), &marker));
    let updates = parts.map(|content| AgentResponseUpdate {
        contents: vec![content],
        ..AgentResponseUpdate::text_part("")
    });
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(
        response.messages[0].contents,
        [with_properties(Content::text("I cannot help."), &marker)]
    );
    assert!(response.messages[0].contents[0].is_refusal());
    // A person sees the refusal.
    assert_eq!(response.text(), "I cannot help.");
}

#[test]
fn test_response_coalescing_preserves_model_output_kind_boundaries() {
    let refusal = with_properties(
        Content::text("I cannot continue."),
        &json!({"model_output_kind": "refusal"}),
    );
    for parts in [
        vec![Content::text("Partial answer."), refusal.clone()],
        vec![refusal, Content::text("Additional context.")],
    ] {
        assert_eq!(joined(parts.clone()), parts);
    }
}

#[test]
fn test_text_coalescing_routes_late_updates_by_opaque_part_id() {
    let part = |key: &str, text: &str| {
        with_properties(
            Content::text(text),
            &json!({"core": {"stream_part_id": key}}),
        )
    };
    let contents = joined(vec![
        part("a", "Fir").with_merge_mode(MergeMode::Append),
        part("b", "Second").with_merge_mode(MergeMode::Append),
        replacing(part("a", "First")),
    ]);
    assert_eq!(texts(&contents), ["First", "Second"]);
}

#[test]
fn test_text_coalescing_preserves_first_serializable_properties() {
    let first = with_raw(Content::text("A").with_property("p", 1), &["r"]);
    let updates = [first, Content::text("B")].map(|content| ChatResponseUpdate {
        message_id: Some("x".to_owned()),
        ..ChatResponseUpdate::new(vec![content])
    });
    let response = ChatResponse::from_updates(updates).unwrap();
    let contents = &response.messages[0].contents;
    assert_eq!(*contents, [Content::text("AB").with_property("p", 1)]);
    assert!(contents[0].raw.is_empty());
}

#[test]
fn test_text_content_add_comprehensive_coverage() {
    let cases: [(&[&str], &[&str]); 7] = [
        (&[], &[]),
        (&["raw1"], &[]),
        (&[], &["raw2"]),
        (&["raw1"], &["raw2"]),
        (&["raw1", "raw2"], &["raw3"]),
        (&["raw1", "raw2"], &["raw3", "raw4"]),
        (&["raw1"], &["raw2", "raw3"]),
    ];
    for (first, later) in cases {
        let sum = add(
            &with_raw(Content::text("Hello"), first),
            &with_raw(Content::text(" World"), later),
        );
        assert_eq!(sum.as_text(), Some("Hello World"));
        assert_eq!(sum.annotations, None);
        assert_eq!(raw_texts(&sum), [first, later].concat());
    }
}

#[test]
fn test_namespaced_additional_properties_helpers_copy_and_merge_one_level() {
    let mut source = map(&json!({"openai": {"item_id": "item-1"}, "application": {"left": 1}}));
    let mut content = Content::text("hello");
    content.additional_properties = source.clone();
    source["openai"]["item_id"] = json!("mutated");
    let properties = &content.additional_properties;
    assert_eq!(
        get_property(properties, "openai", "item_id"),
        Some(&json!("item-1"))
    );
    assert_eq!(get_property(properties, "missing", "key"), None);

    let updated = with_property(properties, "openai", "status", "completed");
    assert_eq!(
        updated["openai"],
        json!({"item_id": "item-1", "status": "completed"})
    );
    assert_eq!(properties["openai"], json!({"item_id": "item-1"}));

    let merged = |incoming_wins: bool| {
        let mut existing = map(&json!({"openai": {"item_id": "old", "left": 1}, "flat": "old"}));
        let incoming = map(&json!({"openai": {"item_id": "new", "right": 2}, "flat": "new"}));
        merge_properties(&mut existing, incoming, incoming_wins);
        Value::Object(existing)
    };
    assert_eq!(
        merged(false),
        json!({"openai": {"item_id": "old", "left": 1, "right": 2}, "flat": "old"})
    );
    assert_eq!(
        merged(true),
        json!({"openai": {"item_id": "new", "left": 1, "right": 2}, "flat": "new"})
    );
}

#[test]
fn test_text_content_merge_modes_and_metadata_winner() {
    let first = with_properties(
        Content::text("delta").with_merge_mode(MergeMode::Append),
        &json!({"openai": {"item_id": "old", "left": 1}}),
    );
    let replacement = with_properties(
        replacing(Content::text("snapshot")),
        &json!({"openai": {"item_id": "new", "right": 2}}),
    );
    let sum = add(&first, &replacement);
    assert_eq!(sum.as_text(), Some("snapshot"));
    assert_eq!(sum.merge_mode, Some(MergeMode::Replace));
    assert_eq!(
        sum.additional_properties["openai"],
        json!({"item_id": "old", "left": 1, "right": 2})
    );
}

#[test]
fn test_text_content_iadd_coverage() {
    let mut first = with_raw(
        Content::text("Hello").with_property("key1", "val1"),
        &["raw1"],
    );
    let later = with_raw(
        Content::text(" World").with_property("key2", "val2"),
        &["raw2"],
    );
    first.join(later).unwrap();
    assert_eq!(first.as_text(), Some("Hello World"));
    assert_eq!(raw_texts(&first), ["raw1", "raw2"]);
    assert_eq!(
        first.additional_properties,
        map(&json!({"key1": "val1", "key2": "val2"}))
    );
}

fn without_text(type_name: &str) -> Content {
    serde_json::from_value(json!({"type": type_name})).unwrap()
}

#[test]
fn test_text_content_add_handles_missing_text() {
    let with_text = Content::text("Hello");
    assert_eq!(
        add(&with_text, &without_text("text")).as_text(),
        Some("Hello")
    );
    assert_eq!(
        add(&without_text("text"), &with_text).as_text(),
        Some("Hello")
    );
}

#[test]
fn test_chat_response_from_updates_coalesces_text_update_without_text() {
    let text = vec![
        Content::text("Hello "),
        without_text("text"),
        Content::text("world"),
    ];
    assert_eq!(texts(&joined(text)), ["Hello world"]);
    let thoughts = vec![
        Content::reasoning("Hello "),
        without_text("text_reasoning"),
        Content::reasoning("world"),
    ];
    assert_eq!(texts(&joined(thoughts)), ["Hello world"]);
}

#[test]
fn test_coalesce_fold_does_not_readd_chunks() {
    let part = |number: usize| {
        let mut content = Content::text(format!("c{number} "));
        content.raw = agent_framework_types::Raw::new(number);
        content
    };
    let contents = joined((0..2000).map(part).collect());
    assert_eq!(contents.len(), 1);
    let expected: String = (0..2000)
        .flat_map(|number| ["c".to_owned(), number.to_string(), " ".to_owned()])
        .collect();
    assert_eq!(contents[0].as_text(), Some(expected.as_str()));
    // The raw value of the first part does not stay.
    let raw: Vec<usize> = contents[0].raw.all().copied().collect();
    assert_eq!(raw, (1..2000).collect::<Vec<_>>());
}

#[test]
fn test_coalesce_detaches_run_head_nested_values() {
    let mut head = Content::text("h ")
        .with_property("k", json!({"nested": 1}))
        .with_annotation(Annotation::citation().with("url", "https://a"));
    let contents = joined(vec![head.clone(), Content::text("t")]);
    head.additional_properties["k"]["nested"] = json!(99);
    head.annotations.as_mut().unwrap()[0].0["url"] = json!("https://mutated");
    assert_eq!(contents[0].additional_properties["k"], json!({"nested": 1}));
    assert_eq!(
        contents[0].annotations.as_ref().unwrap()[0].url(),
        Some("https://a")
    );
}
