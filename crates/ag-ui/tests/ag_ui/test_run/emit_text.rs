use agent_framework_ag_ui::EventWriter;

use super::super::support::*;

/// The annotations of each event.
fn notes(events: &Value) -> Value {
    items(events)
        .map(|event| event["value"]["annotations"].clone())
        .collect()
}

#[test]
fn test_emit_text_basic() {
    let mut flow = Flow::new();
    let content = json!({"type": "text", "text": "Hello world"});
    let events = flow.emit(&content);
    assert_eq!(len(&events), 2);
    assert!(is_filled(&flow.message_id()));
    assert_eq!(flow.text(), "Hello world");
}

#[test]
fn test_emit_text_skip_empty() {
    let mut flow = Flow::new();
    let content = json!({"type": "text", "text": ""});
    let events = flow.emit(&content);
    assert_eq!(len(&events), 0);
}

#[test]
fn test_emit_text_continues_existing_message() {
    let mut flow = Flow::new();
    let id = flow.open_message();
    let content = json!({"type": "text", "text": "more text"});
    let events = flow.emit(&content);
    assert_eq!(len(&events), 1);
    assert_eq!(flow.message_id(), id);
}

#[test]
fn test_emit_text_skips_duplicate_full_message_delta() {
    let mut flow = Flow::new();
    flow.emit(&json!({"type": "text", "text": "Case"}));
    flow.emit(&json!({"type": "text", "text": " complete."}));
    let content = json!({"type": "text", "text": "Case complete."});
    let events = flow.emit(&content);
    assert_eq!(events, json!([]));
    assert_eq!(flow.text(), "Case complete.");
}

#[test]
fn test_emit_text_keeps_repeated_single_chunk_delta() {
    let mut flow = Flow::new();
    let first = flow.emit(&json!({"type": "text", "text": "2"}));
    let second = flow.emit(&json!({"type": "text", "text": "2"}));
    assert_eq!(len(&first), 2);
    assert_eq!(len(&second), 1);
    assert_eq!(flow.text(), "22");
    let mut fresh_flow = Flow::new();
    fresh_flow.emit(&json!({"type": "text", "text": "ha"}));
    let repeated = fresh_flow.emit(&json!({"type": "text", "text": "ha"}));
    assert_eq!(len(&repeated), 1);
    assert_eq!(fresh_flow.text(), "haha");
}

#[test]
fn test_emit_text_skips_when_waiting_for_approval() {
    let mut flow = Flow::new();
    flow.wait();
    let content = json!({"type": "text", "text": "should skip"});
    let events = flow.emit(&content);
    assert_eq!(len(&events), 0);
}

#[test]
fn test_emit_text_annotations_are_json_safe_and_message_linked() {
    let mut flow = Flow::new();
    let annotation = json!({
        "type": "citation",
        "title": "Document",
        "url": "https://example.sharepoint.com/document.pdf",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 6}],
    });
    let content = json!({"type": "text", "text": "Answer", "annotations": [annotation]});
    let events = flow.emit(&content);
    assert_eq!(len(&events), 3);
    let start = &events[0];
    let text = &events[1];
    let citations = &events[2];
    assert_eq!(start["type"], "TEXT_MESSAGE_START");
    assert_eq!(text["type"], "TEXT_MESSAGE_CONTENT");
    assert_eq!(citations["type"], "CUSTOM");
    assert_eq!(citations["name"], "annotations");
    assert_eq!(
        citations["value"],
        json!({
            "messageId": start["messageId"],
            "annotations": [annotation],
        })
    );
    assert_eq!(text["messageId"], start["messageId"]);
}

#[test]
fn test_emit_text_rebases_delta_annotation_spans_and_deduplicates_full_replay() {
    let mut flow = Flow::new();
    let annotation = json!({
        "type": "citation",
        "url": "https://example.com/target",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 6}],
    });
    flow.emit(&json!({"type": "text", "text": "Prefix "}));
    let events = flow.emit(&json!({"type": "text", "text": "target", "annotations": [annotation]}));
    let replay_events = flow.emit(&json!({
        "type": "text",
        "text": "Prefix target",
        "annotations": [{
            "type": "citation",
            "url": "https://example.com/target",
            "annotated_regions": [{"type": "text_span", "start_index": 7, "end_index": 13}],
        }],
    }));
    let citation_event = items(&events)
        .find(|event| event["type"] == "CUSTOM")
        .unwrap();
    assert_eq!(
        citation_event["value"]["annotations"][0]["annotated_regions"],
        json!([{"type": "text_span", "start_index": 7, "end_index": 13}])
    );
    assert_eq!(
        annotation["annotated_regions"],
        json!([{"type": "text_span", "start_index": 0, "end_index": 6}])
    );
    assert_eq!(replay_events, json!([]));
}

#[test]
fn test_emit_text_does_not_rebase_source_coordinate_annotation_spans() {
    let mut flow = Flow::new();
    let annotation = json!({
        "type": "citation",
        "url": "https://example.com/source",
        "annotated_regions": [{"type": "text_span", "start_index": 2, "end_index": 5}],
        "annotated_regions_coordinate_space": "source",
    });
    flow.emit(&json!({"type": "text", "text": "Prefix "}));
    let events = flow.emit(&json!({"type": "text", "text": "target", "annotations": [annotation]}));
    let citation_event = items(&events)
        .find(|event| event["type"] == "CUSTOM")
        .unwrap();
    assert_eq!(citation_event["value"]["annotations"][0], annotation);
}

#[test]
fn test_emit_text_preserves_annotation_only_spans() {
    let mut flow = Flow::new();
    let annotation = json!({
        "type": "citation",
        "url": "https://example.com/target",
        "annotated_regions": [{"type": "text_span", "start_index": 7, "end_index": 13}],
    });
    flow.emit(&json!({"type": "text", "text": "Prefix target"}));
    let events = flow.emit(&json!({"type": "text", "text": "", "annotations": [annotation]}));
    let citation_event = items(&events)
        .find(|event| event["type"] == "CUSTOM")
        .unwrap();
    assert_eq!(
        citation_event["value"]["annotations"][0]["annotated_regions"],
        annotation["annotated_regions"]
    );
}

#[test]
fn test_emit_text_annotation_only_update_starts_a_message_without_an_empty_delta() {
    let mut flow = Flow::new();
    let annotation = json!({"type": "citation", "url": "https://example.com/document"});
    let events = flow.emit(&json!({"type": "text", "text": "", "annotations": [annotation]}));
    let text_events = flow.emit(&json!({"type": "text", "text": "Answer"}));
    assert_eq!(len(&events), 2);
    assert_eq!(events[0]["type"], "TEXT_MESSAGE_START");
    assert_eq!(events[1]["type"], "CUSTOM");
    assert_eq!(
        events[1]["value"],
        json!({"messageId": events[0]["messageId"], "annotations": [annotation]})
    );
    assert_eq!(len(&text_events), 1);
    assert_eq!(text_events[0]["type"], "TEXT_MESSAGE_CONTENT");
    assert_eq!(text_events[0]["messageId"], events[0]["messageId"]);
    assert_eq!(text_events[0]["delta"], "Answer");
}

#[test]
fn test_emit_text_replay_emits_only_new_annotations() {
    let mut flow = Flow::new();
    let first = json!({"type": "citation", "url": "https://example.com/first"});
    let second = json!({"type": "citation", "url": "https://example.com/second"});
    flow.emit(&json!({"type": "text", "text": "Answer", "annotations": [first]}));
    let events =
        flow.emit(&json!({"type": "text", "text": "Answer", "annotations": [first, second]}));
    let replay_events =
        flow.emit(&json!({"type": "text", "text": "Answer", "annotations": [first, second]}));
    let text_events = of_type(&events, "TEXT_MESSAGE_CONTENT");
    let citation_events = of_type(&events, "CUSTOM");
    assert_eq!(each(&text_events, "delta"), json!(["Answer"]));
    assert_eq!(notes(&citation_events), json!([[first, second]]));
    let replay_text_events = of_type(&replay_events, "TEXT_MESSAGE_CONTENT");
    assert_eq!(each(&replay_text_events, "delta"), json!(["Answer"]));
    let replay_citation_events = of_type(&replay_events, "CUSTOM");
    assert_eq!(notes(&replay_citation_events), json!([[first, second]]));
    assert_eq!(flow.text(), "AnswerAnswerAnswer");
}

#[test]
fn test_emit_text_preserves_identical_annotation_occurrences() {
    let mut flow = Flow::new();
    let annotation = json!({"type": "citation", "file_id": "file-123"});
    flow.emit(&json!({"type": "text", "text": "Answer"}));
    let first_events = flow.emit(&json!({"type": "text", "text": "", "annotations": [annotation]}));
    let second_events =
        flow.emit(&json!({"type": "text", "text": "", "annotations": [annotation]}));
    let replay_events = flow
        .emit(&json!({"type": "text", "text": "Answer", "annotations": [annotation, annotation]}));
    assert_eq!((len(&first_events), len(&second_events)), (1, 1));
    assert!(items(&chain(&[&first_events, &second_events])).all(|event| event["type"] == "CUSTOM"));
    let replay_text_events = of_type(&replay_events, "TEXT_MESSAGE_CONTENT");
    assert_eq!(each(&replay_text_events, "delta"), json!(["Answer"]));
    let replay_citation_events = of_type(&replay_events, "CUSTOM");
    assert_eq!(
        notes(&replay_citation_events),
        json!([[annotation, annotation]])
    );
}

#[test]
fn test_emit_text_annotations_respect_suppression() {
    let hidden = Flow(EventWriter::new().hide_text(true));
    let mut waiting = Flow::new();
    waiting.wait();
    for mut flow in [hidden, waiting] {
        let content = json!({
            "type": "text",
            "text": "Answer",
            "annotations": [{"type": "citation", "url": "https://example.com"}],
        });
        let events = flow.emit(&content);
        assert_eq!(events, json!([]));
        assert!(flow.message_id().is_null());
    }
}

#[test]
fn test_emit_text_skips_when_skip_text_flag() {
    let mut flow = Flow(EventWriter::new().hide_text(true));
    let events = flow.emit(&json!({"type": "text", "text": "should skip"}));
    assert_eq!(len(&events), 0);
}

#[test]
fn test_emit_text_keeps_repeated_annotated_single_chunk_delta() {
    let mut flow = Flow::new();
    let first = flow.emit(&json!({
        "type": "text",
        "text": "ha",
        "annotations": [{"type": "citation", "url": "https://example.com/a"}],
    }));
    let second = flow.emit(&json!({
        "type": "text",
        "text": "ha",
        "annotations": [{"type": "citation", "url": "https://example.com/b"}],
    }));
    assert_eq!(flow.text(), "haha");
    let text_events = of_type(&chain(&[&first, &second]), "TEXT_MESSAGE_CONTENT");
    assert_eq!(each(&text_events, "delta"), json!(["ha", "ha"]));
    let citation_events = of_type(&chain(&[&first, &second]), "CUSTOM");
    assert_eq!(len(&citation_events), 2);
}

#[test]
fn test_emit_text_suppresses_cumulative_annotated_replay_after_one_chunk() {
    let mut flow = Flow::new();
    let first_citation = json!({"type": "citation", "url": "https://example.com/first"});
    flow.emit(&json!({"type": "text", "text": "Answer", "annotations": [first_citation]}));
    let replay = flow.emit(&json!({
        "type": "text",
        "text": "Answer",
        "annotations": [first_citation, {"type": "citation", "url": "https://example.com/second"}],
    }));
    assert_eq!(flow.text(), "AnswerAnswer");
    let text_events = of_type(&replay, "TEXT_MESSAGE_CONTENT");
    assert_eq!(each(&text_events, "delta"), json!(["Answer"]));
    let citation_events = of_type(&replay, "CUSTOM");
    assert_eq!(len(&citation_events), 1);
    assert_eq!(
        each(&citation_events[0]["value"]["annotations"], "url"),
        json!(["https://example.com/first", "https://example.com/second"])
    );
    let mut multi_flow = Flow::new();
    multi_flow.emit(&json!({"type": "text", "text": "Pre "}));
    multi_flow.emit(&json!({"type": "text", "text": "fix"}));
    let replay_events = multi_flow.emit(&json!({"type": "text", "text": "Pre fix"}));
    assert_eq!(replay_events, json!([]));
    assert_eq!(multi_flow.text(), "Pre fix");
    let mut same_flow = Flow::new();
    let same = json!({"type": "citation", "url": "https://example.com/same"});
    same_flow.emit(&json!({"type": "text", "text": "ha", "annotations": [same]}));
    let repeat = same_flow.emit(&json!({"type": "text", "text": "ha", "annotations": [same]}));
    assert_eq!(same_flow.text(), "haha");
    let text_events = of_type(&repeat, "TEXT_MESSAGE_CONTENT");
    assert_eq!(each(&text_events, "delta"), json!(["ha"]));
    let repeat_citations = of_type(&repeat, "CUSTOM");
    assert_eq!(notes(&repeat_citations), json!([[same]]));
}
