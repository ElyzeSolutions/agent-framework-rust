//! Contents as items and events.

use agent_framework_core::types::{Content, MergeMode, ToolOutput, UsageDetails};
use agent_framework_foundry_hosting_responses::testkit::{Tracker, messages_of_input};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::support::{content, map, of_type, text, types};

/// Writes these contents and ends the answer.
pub(super) fn run(contents: &[Content]) -> (Vec<Value>, Tracker) {
    let mut tracker = Tracker::new("resp_search");
    for content in contents {
        tracker.add(content, None, None).unwrap();
    }
    tracker.close_all();
    (tracker.events(), tracker)
}

fn refusal() -> Content {
    content(json!({
        "type": "text", "text": "I cannot help.",
        "additional_properties": {"model_output_kind": "refusal"},
    }))
}

#[test]
fn test_output_item_tracker_emits_native_refusal_events_for_marked_text() {
    let mut tracker = Tracker::new("resp_refusal");
    tracker.add(&refusal(), Some("msg_refusal"), None).unwrap();
    tracker.close(false);
    let expected = [
        "response.output_item.added",
        "response.content_part.added",
        "response.refusal.delta",
        "response.refusal.done",
        "response.content_part.done",
        "response.output_item.done",
    ];
    assert_eq!(types(&tracker.events()), expected);
}

/// The output of a tool. An object with a known type is a content.
fn output_of(output: &Value) -> ToolOutput {
    match output {
        Value::Array(items) => ToolOutput::List(items.iter().map(output_of).collect()),
        Value::Object(map) if map.contains_key("type") => content(output.clone()).into(),
        other => ToolOutput::Json(other.clone()),
    }
}

#[test]
fn test_output_item_tracker_emits_image_generation_result_as_base64() {
    const IMAGE: &str = "iVBORw0KGgo=";
    let uri = |uri: &str| json!({"type": "uri", "uri": uri, "media_type": "image/png"});
    let data = |uri: &str| json!({"type": "data", "uri": uri, "media_type": "image/png"});
    let good = data("data:image/png;base64,iVBORw0KGgo=");
    let cases = [
        (good.clone(), IMAGE),
        (json!([good]), IMAGE),
        (json!([{"type": "text", "text": "caption"}, good]), IMAGE),
        (json!(["caption", good]), IMAGE),
        (json!(IMAGE), IMAGE),
        (
            data("data:image/png;name=cat.png;base64,iVBORw0KGgo="),
            IMAGE,
        ),
        (
            json!([data("data:image/png;base64,not-base64!"), good]),
            IMAGE,
        ),
        (uri("https://example.com/cat.png"), ""),
        (data("data:image/svg+xml,%3Csvg%3E%3C/svg%3E"), ""),
        (data("data:image/png;base64,not-base64!"), ""),
        (data("data:image/png;base64,iVBORw0KGgo"), ""),
        (data("data:image/png;base64,iVBOR\nw0KGgo="), ""),
        (data("data:image/png;base64,"), ""),
        (data("data:text/plain,x;base64,iVBORw0KGgo="), ""),
        (json!({"type": "hosted_file", "file_id": "file_1"}), ""),
        (json!("https://example.com/cat.png"), ""),
        (json!("not-base64!"), ""),
        (json!(""), ""),
        (json!({"result": IMAGE}), ""),
    ];
    for (outputs, expected) in cases {
        let logs = Logs::start();
        let result = Content::image_generation_result("ig_1", output_of(&outputs));
        let (events, _) = run(&[result]);
        let done = of_type(&events, "response.output_item.done");
        assert_eq!(done.len(), 1, "{outputs}");
        assert_eq!(done[0]["item"]["type"], "image_generation_call");
        assert_eq!(done[0]["item"]["result"], expected, "{outputs}");
        let warnings = logs.warnings();
        let is_missed = warnings.iter().any(|it| it.contains("has no base64 image"));
        assert_eq!(is_missed, expected.is_empty(), "{outputs}");
    }
}

#[test]
fn test_output_item_tracker_keeps_mixed_text_and_refusal_in_one_message() {
    let mut tracker = Tracker::new("resp_mixed");
    for content in [text("Partial answer."), refusal()] {
        tracker.add(&content, Some("msg_mixed"), None).unwrap();
    }
    tracker.close(false);
    let events = tracker.events();
    let expected = [
        "response.output_item.added",
        "response.content_part.added",
        "response.output_text.delta",
        "response.output_text.done",
        "response.content_part.done",
        "response.content_part.added",
        "response.refusal.delta",
        "response.refusal.done",
        "response.content_part.done",
        "response.output_item.done",
    ];
    assert_eq!(types(&events), expected);
    let (first, last) = (&events[0]["item"], &events[9]["item"]);
    assert_eq!(first["id"], last["id"]);
    let parts = last["content"].as_array().unwrap();
    assert_eq!(types(parts), ["output_text", "refusal"]);
    let begun = of_type(&events, "response.content_part.added");
    let begun = begun
        .iter()
        .map(|event| (&event["content_index"], &event["part"]["type"]));
    let expected = [
        (&json!(0), &json!("output_text")),
        (&json!(1), &json!("refusal")),
    ];
    assert!(begun.eq(expected));
}

#[test]
fn test_output_item_tracker_scopes_replace_usage_to_its_source() {
    let counts = |input: i64, output: i64| {
        let counts = UsageDetails::new().with(UsageDetails::INPUT, input);
        counts.with(UsageDetails::OUTPUT, output)
    };
    let mut tracker = Tracker::new("resp_usage");
    tracker.save_usage(&counts(7, 1));
    let mut tracker = tracker.restart().unwrap();
    let mut record = |source: &str, input: i64, mode: MergeMode| {
        let mut usage = Content::usage(counts(input, input / 10));
        usage.merge_mode = Some(mode);
        tracker.add(&usage, None, Some(source)).unwrap();
        if input == 70 {
            tracker.close_source(Some("a"));
        }
    };
    record("a", 100, MergeMode::Append);
    record("b", 30, MergeMode::Replace);
    record("a", 250, MergeMode::Replace);
    record("b", 70, MergeMode::Replace);
    record("a", 40, MergeMode::Replace);
    let usage = tracker.usage().unwrap();
    assert_eq!(usage["input_tokens"], 367);
    assert_eq!(usage["output_tokens"], 37);
}

#[test]
fn test_item_to_message_marks_refusal_text() {
    let item = json!({
        "type": "message", "role": "assistant",
        "content": [{"type": "refusal", "refusal": "I cannot help."}],
    });
    let messages = messages_of_input(&[map(item)]).unwrap();
    let content = &messages[0].contents[0];
    assert_eq!(content.as_text(), Some("I cannot help."));
    assert!(content.is_refusal());
    let expected =
        json!({"core": {"model_output_kind": "refusal"}, "model_output_kind": "refusal"});
    assert_eq!(
        Value::Object(content.additional_properties.clone()),
        expected
    );
}
