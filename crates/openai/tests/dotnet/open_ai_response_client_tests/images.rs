//! Images that the service draws while the program watches.

use agent_framework_core::types::{Content, ContentKind, ToolOutput};
use agent_framework_openai::request::ImageGeneration;
use serde_json::{Value, json};

use super::events::{Seen, about, answer, at, completed, contents, stream};
use crate::requests::{hello, with_tools};

const ID: &str = "img_call_1";
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn draw(partial: &[&str], last: &str, tool: ImageGeneration) -> Seen {
    let item = |status: &str| json!({"type": "image_generation_call", "id": ID, "status": status});
    let mut done = item("completed");
    done["result"] = json!(last);
    let here = || json!({"item_id": ID});
    let mut events = vec![
        about("created", answer("resp_1", "in_progress", json!([]))),
        about("in_progress", answer("resp_1", "in_progress", json!([]))),
        at("output_item.added", 0, json!({"item": item("in_progress")})),
        at("image_generation_call.in_progress", 0, here()),
        at("image_generation_call.generating", 0, here()),
    ];
    events.extend(partial.iter().enumerate().map(|(number, image)| {
        let image =
            json!({"item_id": ID, "partial_image_index": number, "partial_image_b64": image});
        at("image_generation_call.partial_image", 0, image)
    }));
    events.push(at("output_item.done", 0, json!({"item": done})));
    events.push(completed("resp_1", json!([done]), [15, 0]));
    let seen = stream(&events, hello(with_tools(vec![tool.into()])));
    assert_eq!(seen.updates.len(), events.len());
    seen
}

/// The images as they arrive: the bytes, the media type, and the number of a partial one.
fn live(seen: &Seen) -> Vec<(Vec<u8>, String, Option<Value>)> {
    seen.parts(image_of)
}

fn image_of(kind: &ContentKind) -> Option<(Vec<u8>, String, Option<Value>)> {
    let ContentKind::ImageGenerationResult(result) = kind else {
        return None;
    };
    assert_eq!(result.image_id.as_deref(), Some(ID));
    let Some(ToolOutput::Content(image)) = &result.outputs else {
        panic!("{result:?}")
    };
    let props = &image.additional_properties;
    let number = props.get("partial_image_index").cloned();
    assert_eq!(number.is_some(), props.contains_key("is_partial_image"));
    Some((bytes(image), image.media_type().unwrap().to_owned(), number))
}

fn bytes(image: &Content) -> Vec<u8> {
    image.bytes().unwrap().unwrap()
}

fn tool(size: &str, format: &str, partial_images: Option<u32>) -> ImageGeneration {
    ImageGeneration {
        model: Some("gpt-image-1".to_owned()),
        size: Some(size.to_owned()),
        output_format: Some(format.to_owned()),
        partial_images,
        ..ImageGeneration::default()
    }
}

#[test]
fn hosted_image_generation_tool_streaming() {
    let seen = draw(&[PNG], PNG, tool("1024x1024", "png", None));
    let sent = json!([{
        "type": "image_generation",
        "model": "gpt-image-1",
        "size": "1024x1024",
        "output_format": "png",
    }]);
    assert_eq!(seen.body["tools"], sent);
    let calls = seen.parts(|kind| match kind {
        ContentKind::ImageGenerationCall(call) => call.image_id.clone(),
        _ => None,
    });
    assert!(!calls.is_empty() && calls.iter().all(|id| id == ID));
    let images = live(&seen);
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].2, Some(json!(0)));
    assert_eq!(images[1].2, None);
    assert!(images.iter().all(|image| image.1 == "image/png"));
    let usage = seen.answer().usage_details.as_ref().unwrap();
    assert_eq!(usage.get("input_token_count"), Some(15));
}

#[test]
fn hosted_image_generation_tool_streaming_multiple_images() {
    let partial = ["SGVsbG8x", "SGVsbG8y", "SGVsbG8z"];
    let seen = draw(&partial, "SGVsbG8z", tool("512x512", "webp", Some(3)));
    assert_eq!(seen.body["tools"][0]["partial_images"], 3);
    assert_eq!(seen.body["tools"][0]["output_format"], "webp");
    let numbers: Vec<_> = live(&seen).into_iter().map(|image| image.2).collect();
    let wanted = [Some(json!(0)), Some(json!(1)), Some(json!(2)), None];
    assert_eq!(numbers, wanted);
}

#[test]
fn hosted_image_generation_tool_streaming_yields_final_image_after_partial_images() {
    let partial = ["UGFydGlhbDE=", "UGFydGlhbDI=", "UGFydGlhbDM="];
    let seen = draw(&partial, "RmluYWw=", tool("1024x1024", "png", Some(3)));
    let images: Vec<_> = live(&seen).into_iter().map(|image| image.0).collect();
    let wanted: [&[u8]; 4] = [b"Partial1", b"Partial2", b"Partial3", b"Final"];
    assert_eq!(images, wanted);
    // Python keeps the partial images in the joined answer. The complete one is the last, and has no mark.
    let joined = contents(seen.answer()).iter();
    let joined: Vec<_> = joined
        .filter_map(|content| image_of(&content.kind))
        .collect();
    let last = joined.last().unwrap();
    assert_eq!((&*last.0, &last.2), (&b"Final"[..], &None));
}
