use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_hosting_openai::responses::{
    ResponseHead, messages_from_responses_input, responses_from_run,
};
use serde_json::{Value, json};

fn read(part: Value) -> Content {
    let input = json!([{"role": "user", "content": [part]}]);
    messages_from_responses_input(&input).unwrap()[0].contents[0].clone()
}

fn write(content: Content) -> Value {
    let answer = AgentResponse::new(vec![Message::new(Role::ASSISTANT, vec![content])]);
    let answer = responses_from_run(&answer, &ResponseHead::new("resp_1", None)).unwrap();
    answer["output"][0].clone()
}

/// The part goes to a content and back without a change.
fn check_round_trip(part: Value) -> Content {
    let content = read(part.clone());
    assert_eq!(write(content.clone())["content"][0], part);
    content
}

#[test]
fn response_image_preserves_source_and_detail() {
    for (uri, detail) in [
        ("data:image/png;base64,AQI=", Some("low")),
        ("https://example.test/notebook.png", Some("high")),
        ("https://example.test/notebook.png", None),
    ] {
        let mut part = json!({"type": "input_image", "image_url": uri});
        if let Some(detail) = detail {
            part["detail"] = json!(detail);
        }
        let content = read(part);
        let again = write(content);
        assert_eq!(again["content"][0]["image_url"], uri);
        assert_eq!(again["content"][0]["detail"], detail.unwrap_or("auto"));
    }
}

#[test]
fn response_attachments_round_trip_hosted_image_and_inline_file() {
    let image = read(json!({"type": "input_image", "file_id": "file_example", "detail": "high"}));
    assert_eq!(image.to_json()["file_id"], "file_example");
    let file = read(json!({"type": "input_file", "file_data": "AQI=", "filename": "report.bin"}));
    assert_eq!(
        file.to_json()["uri"],
        "data:application/octet-stream;base64,AQI="
    );
}

#[test]
fn response_reasoning_text_exports_only_display_text() {
    let item = write(Content::reasoning("Checking availability"));
    assert_eq!(item["type"], "reasoning");
    assert!(item.to_string().contains("Checking availability"));
}

#[test]
fn response_input_preserves_wire_shape_and_message_order() {
    let input =
        json!([{"role": "user", "content": "Start"}, {"role": "assistant", "content": "Done"}]);
    let read = messages_from_responses_input(&input).unwrap();
    let shown: Vec<_> = read
        .iter()
        .map(|message| (message.role.as_str(), message.contents[0].as_text()))
        .collect();
    assert_eq!(
        shown,
        [("user", Some("Start")), ("assistant", Some("Done"))]
    );
}

#[test]
fn response_input_rejects_shapes_other_than_text_and_messages() {
    for input in [json!({}), json!(17)] {
        assert!(messages_from_responses_input(&input).is_err());
    }
}

#[test]
fn input_message_content_round_trips_ordered_text_and_image_parts() {
    let input = json!([{"role": "user", "content": [
        {"type": "input_text", "text": "Describe the diagram"},
        {"type": "input_image", "image_url": "https://example.com/diagram.png", "detail": "low"},
    ]}]);
    let read = messages_from_responses_input(&input).unwrap();
    let contents = &read[0].contents;
    assert_eq!(contents[0].as_text(), Some("Describe the diagram"));
    let image = contents[1].to_json();
    assert_eq!(image["uri"], "https://example.com/diagram.png");
    assert_eq!(image["additional_properties"]["detail"], "low");
}

#[test]
fn response_content_maps_inline_data_without_losing_wire_metadata() {
    check_round_trip(
        json!({"type": "input_image", "image_url": "data:image/png;base64,AQI=", "detail": "low"}),
    );
    check_round_trip(
        json!({"type": "input_file", "file_data": "data:application/pdf;base64,AQI=", "filename": "menu.pdf"}),
    );
}

#[test]
fn response_content_preserves_hosted_image_identity_and_detail() {
    let hosted =
        read(json!({"type": "input_image", "file_id": "file_menu", "detail": "high"})).to_json();
    assert_eq!(hosted["file_id"], "file_menu");
    assert_eq!(hosted["additional_properties"]["detail"], "high");
}

#[test]
fn response_content_round_trips_hosted_document() {
    let content =
        read(json!({"type": "input_file", "file_id": "file_menu", "filename": "menu.pdf"}));
    let again = write(content);
    assert_eq!(
        (
            &again["content"][0]["type"],
            &again["content"][0]["file_id"]
        ),
        (&json!("input_file"), &json!("file_menu"))
    );
}

#[test]
fn response_content_does_not_treat_function_calls_as_message_parts() {
    let item = write(Content::function_call("call_forecast", "forecast", "{}"));
    assert_eq!(item["type"], "function_call");
    assert_eq!(item.get("content"), None);
}
