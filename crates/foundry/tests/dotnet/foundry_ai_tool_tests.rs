//! `FoundryAIToolTests.cs`: tools on the wire, and an image that comes at the end only.

use agent_framework_core::types::ContentKind;
use agent_framework_core::{ChatOptions, Delivery};
use agent_framework_foundry::tools::{ImageGeneration, computer};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::body;
use crate::foundry::{client_of, read, send};
use crate::requests::{Service, hello, with_tools};

#[test]
fn create_computer_tool_parameterless_is_sent_as_ga_computer_tool_on_the_wire_async() {
    let service = Service::new();
    let options = with_tools(vec![computer()]);
    let request = hello(options).with_delivery(Delivery::Whole);
    send(&client_of(&service), request).unwrap();
    assert_eq!(service.body()["tools"], json!([{"type": "computer"}]));
}

#[test]
fn hosted_image_generation_tool_streaming_without_partial_images_yields_final_image_async() {
    let item = |more: Value| {
        let mut item = json!({"type": "image_generation_call", "id": "img_call_final"});
        let more = more.as_object().unwrap().clone();
        item.as_object_mut().unwrap().extend(more);
        item
    };
    let started = item(json!({"status": "in_progress"}));
    let done = item(json!({"status": "completed", "result": "RmluYWw="}));
    let step = |kind| json!({"type": kind, "item_id": "img_call_final", "output_index": 0});
    let events = [
        json!({"type": "response.created", "response": {"id": "r", "output": []}}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": started}),
        step("response.image_generation_call.in_progress"),
        step("response.image_generation_call.generating"),
        json!({"type": "response.output_item.done", "output_index": 0, "item": done.clone()}),
        json!({
            "type": "response.completed",
            "response": {"id": "r", "status": "completed", "output": [done]},
        }),
    ];
    let service = Service::with(StatusCode::OK, &json!(body(&events)));
    let tool = ImageGeneration {
        model: Some("gpt-image-1".into()),
        output_format: Some("jpeg".into()),
        ..ImageGeneration::default()
    };
    let options: ChatOptions = with_tools(vec![tool.into()]);
    let read = read(&client_of(&service), hello(options));
    let contents = read.updates.iter().flat_map(|update| &update.contents);
    let results = contents.filter_map(|content| match &content.kind {
        ContentKind::ImageGenerationResult(result) => Some(result),
        _ => None,
    });
    let [result] = <[_; 1]>::try_from(results.collect::<Vec<_>>()).unwrap();
    assert_eq!(result.image_id.as_deref(), Some("img_call_final"));
    let image = json!(result.outputs);
    assert_eq!(image["uri"], "data:image/png;base64,RmluYWw=", "{image}");
}
