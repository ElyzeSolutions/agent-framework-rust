use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_hosting_openai::chat_completions::messages_from_chat_completions;
use agent_framework_hosting_openai::responses::messages_from_responses_input;
use agent_framework_testkit::{Act, ScriptedAgent};
use serde_json::{Value, json};

use crate::server::hosting;

fn read(part: Value) -> Content {
    let input = json!([{"role": "user", "content": [part]}]);
    messages_from_responses_input(&input).unwrap()[0].contents[0].clone()
}

/// The first item of an answer with this content.
async fn write(content: Content) -> Value {
    let message = Message::new(Role::ASSISTANT, vec![content]);
    let act = Act::Say(Box::new(AgentResponse::new(vec![message])));
    let answer = hosting(ScriptedAgent::new(act))
        .respond(json!({"input": "Hi"}))
        .await;
    answer["output"][0].clone()
}

/// The part goes to a content and back without a change.
async fn check_round_trip(part: Value) {
    let again = write(read(part.clone())).await;
    assert_eq!(again["content"][0], part);
}

#[tokio::test]
async fn response_image_preserves_source_and_detail() {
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
        let again = write(content).await;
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

#[tokio::test]
async fn response_reasoning_text_exports_only_display_text() {
    let item = write(Content::reasoning("Checking availability")).await;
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

#[tokio::test]
async fn response_content_maps_inline_data_without_losing_wire_metadata() {
    check_round_trip(
        json!({"type": "input_image", "image_url": "data:image/png;base64,AQI=", "detail": "low"}),
    )
    .await;
    check_round_trip(
        json!({"type": "input_file", "file_data": "data:application/pdf;base64,AQI=", "filename": "menu.pdf"}),
    ).await;
}

#[test]
fn response_content_preserves_hosted_image_identity_and_detail() {
    let hosted =
        read(json!({"type": "input_image", "file_id": "file_menu", "detail": "high"})).to_json();
    assert_eq!(hosted["file_id"], "file_menu");
    assert_eq!(hosted["additional_properties"]["detail"], "high");
}

#[tokio::test]
async fn response_content_round_trips_hosted_document() {
    let content =
        read(json!({"type": "input_file", "file_id": "file_menu", "filename": "menu.pdf"}));
    let again = write(content).await;
    assert_eq!(
        (
            &again["content"][0]["type"],
            &again["content"][0]["file_id"]
        ),
        (&json!("input_file"), &json!("file_menu"))
    );
}

#[tokio::test]
async fn response_content_does_not_treat_function_calls_as_message_parts() {
    let item = write(Content::function_call("call_forecast", "forecast", "{}")).await;
    assert_eq!(item["type"], "function_call");
    assert_eq!(item.get("content"), None);
}

fn chat_contents(content: Value) -> Option<Vec<Value>> {
    let messages = json!([{"role": "user", "content": content}]);
    let messages = messages_from_chat_completions(&messages).ok()?;
    let contents = messages[0].contents.iter();
    Some(
        contents
            .map(|content| Value::Object(content.to_json()))
            .collect(),
    )
}

#[test]
fn message_content_normalizes_empty_multipart_input() {
    let contents = chat_contents(json!([])).unwrap();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0]["text"], "");
}

#[test]
fn message_content_rejects_unsupported_json_shape() {
    for content in [json!(17), json!({"text": "Unexpected object"})] {
        assert_eq!(chat_contents(content), None);
    }
}

#[test]
fn message_content_round_trips_ordered_parts() {
    let contents = chat_contents(json!([
        {"type": "text", "text": "Describe this"},
        {"type": "image_url", "image_url": {"url": "https://example.test/cloud.png", "detail": "low"}},
    ]))
    .unwrap();
    assert_eq!(contents[0]["text"], "Describe this");
    assert_eq!(contents[1]["uri"], "https://example.test/cloud.png");
    assert_eq!(contents[1]["additional_properties"]["detail"], "low");
}
