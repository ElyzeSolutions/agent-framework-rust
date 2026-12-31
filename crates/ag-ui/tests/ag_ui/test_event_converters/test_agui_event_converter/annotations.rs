//! Annotations that come after their text, and the end of an answer.

use super::*;

#[test]
fn test_annotations_custom_event_restores_content() {
    let annotations = json!([{
        "type": "citation",
        "title": "Document",
        "url": "https://example.sharepoint.com/document.pdf",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 6}],
    }]);
    for event_type in ["CUSTOM", "CUSTOM_EVENT", "custom_event"] {
        let value = json!({"messageId": "msg_citations", "annotations": annotations});
        let event = json!({"type": event_type, "name": "annotations", "value": value});
        let mut converter = EventConverter::default();
        convert(
            &mut converter,
            &json!({"type": "TEXT_MESSAGE_START", "messageId": "another-message"}),
        );
        let update = convert(&mut converter, &event);
        assert_eq!(update["message_id"], "msg_citations");
        assert_eq!(len(&update["contents"]), 1);
        assert_eq!(update["contents"][0]["type"], "text");
        assert_eq!(update["contents"][0]["text"], "");
        assert_eq!(update["contents"][0]["annotations"], annotations);
        assert_eq!(
            update["additional_properties"]["ag_ui_custom_event"]["value"],
            value
        );
    }
}

#[test]
fn test_annotation_finalizer_targets_an_existing_message_after_later_events() {
    let annotations = json!([{
        "type": "citation",
        "url": "https://example.com/first",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 5}],
    }]);
    let events = json!([
        {"type": "TEXT_MESSAGE_START", "messageId": "m1"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": "First"},
        {"type": "TEXT_MESSAGE_START", "messageId": "m2"},
        {"type": "TEXT_MESSAGE_CONTENT", "messageId": "m2", "delta": "Second"},
        {"type": "TOOL_CALL_RESULT", "toolCallId": "call-1", "result": "done"},
        {
            "type": "CUSTOM",
            "name": "annotations",
            "value": {"messageId": "m1", "annotations": annotations},
        },
    ]);
    let answer = chat_answer(&join_updates(updates_of(&events)).unwrap());
    assert_eq!(
        texts_by_id(&answer),
        json!([["m1", "First"], ["m2", "Second"], [null, ""]])
    );
    assert_eq!(
        answer["messages"][0]["contents"][0]["annotations"],
        annotations
    );
}

#[test]
fn test_malformed_annotations_custom_event_preserves_metadata() {
    for value in [
        json!(null),
        json!({"annotations": []}),
        json!({"messageId": 123, "annotations": []}),
        json!({"messageId": "msg_citations", "annotations": "invalid"}),
        json!({"messageId": "msg_citations", "annotations": ["invalid"]}),
    ] {
        let event = json!({"type": "CUSTOM", "name": "annotations", "value": value});
        let (update, logs) = logs_of(|| convert(&mut EventConverter::default(), &event));
        assert_eq!(update["contents"], json!([]));
        assert_eq!(
            update["additional_properties"]["ag_ui_custom_event"]["value"],
            value
        );
        assert!(has(logs.join("\n"), "annotations"));
    }
}

#[test]
fn test_finalizer_preserves_rebuilt_empty_message_with_response_event_metadata() {
    let annotations = json!([{"type": "citation", "url": "https://example.test/source"}]);
    let mut original = ChatResponse::new(messages(&json!([
        {
            "role": "assistant",
            "message_id": "m1",
            "contents": [{"type": "text", "text": "First", "annotations": annotations}],
        },
        {"role": "assistant", "message_id": "m2", "contents": [{"type": "text", "text": ""}]},
    ])));
    original.additional_properties = object(&json!({
        "ag_ui_custom_event": {
            "name": "annotations",
            "value": {"messageId": "m1", "annotations": annotations},
        },
    }));

    let answer = chat_answer(&join_updates(original.to_updates()).unwrap());

    assert_eq!(texts_by_id(&answer), json!([["m1", "First"], ["m2", ""]]));
    assert_eq!(
        answer["messages"][0]["contents"][0]["annotations"],
        annotations
    );
    assert_eq!(answer["properties"], json!(original.additional_properties));
}

#[test]
fn test_agent_finalizer_preserves_metadata_from_annotation_only_update() {
    #[derive(Deserialize)]
    struct Answer {
        reply: String,
    }
    let annotations = json!([{"type": "citation", "url": "https://example.test/source"}]);
    let properties = json!({
        "ag_ui_custom_event": {
            "name": "annotations",
            "value": {"messageId": "m1", "annotations": annotations},
        },
    });
    let updates = json!([
        {"role": "assistant", "message_id": "m1", "contents": [{"type": "text", "text": "First"}]},
        {
            "role": "assistant",
            "message_id": "m2",
            "contents": [{"type": "text", "text": r#"{"reply":"Second"}"#}],
        },
        {
            "role": "assistant",
            "message_id": "m1",
            "contents": [{"type": "text", "text": "", "annotations": annotations}],
            "response_id": "response-2",
            "finish_reason": "stop",
            "continuation_token": {"cursor": "next"},
            "additional_properties": properties,
        },
    ]);
    let updates = items(&updates).map(chat_update).enumerate();
    let updates = updates.map(|(index, mut update)| {
        update.raw = Raw::new(index);
        update
    });

    let response = AgentResponse::from(join_updates(updates).unwrap());

    let answer = json!({"messages": as_json(&response.messages)});
    assert_eq!(
        texts_by_id(&answer),
        json!([["m1", "First"], ["m2", r#"{"reply":"Second"}"#]])
    );
    assert_eq!(
        answer["messages"][0]["contents"][0]["annotations"],
        annotations
    );
    assert_eq!(response.response_id.as_deref(), Some("response-2"));
    assert_eq!(as_json(&response.finish_reason), "stop");
    assert_eq!(
        as_json(&response.continuation_token),
        json!({"cursor": "next"})
    );
    assert_eq!(
        response.raw.all::<usize>().copied().collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(json!(response.additional_properties), properties);
    assert_eq!(response.parse::<Answer>().unwrap().unwrap().reply, "Second");
}
