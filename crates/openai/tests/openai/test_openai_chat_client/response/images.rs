//! Images that the service makes.

use agent_framework_core::types::{Content, ContentKind};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::answers::{contents, done, to_json, types, update};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake_png_data_here";
const JPEG: &[u8] = b"\xff\xd8\xfffake_jpeg_data";
const WEBP: &[u8] = b"RIFF\x12\x00\x00\x00WEBPVP8 fake_data";

fn item(result: Option<&[u8]>) -> Value {
    json!({
        "type": "image_generation_call",
        "id": "ig_123",
        "status": "completed",
        "result": result.map(|bytes| STANDARD.encode(bytes)),
    })
}

fn image_json(media_type: &str, bytes: &[u8]) -> Value {
    json!({
        "type": "data",
        "uri": format!("data:{media_type};base64,{}", STANDARD.encode(bytes)),
        "media_type": media_type,
        "additional_properties": {},
    })
}

/// Checks the call and the result with this image.
fn check(contents: &[Content], outputs: &Value) {
    assert_eq!(
        types(contents),
        ["image_generation_tool_call", "image_generation_tool_result"]
    );
    for content in contents {
        assert_eq!(to_json(content)["image_id"], "ig_123");
    }
    let found = to_json(&contents[1]);
    assert_eq!(found.get("outputs").unwrap_or(&Value::Null), outputs);
}

#[test]
fn test_parse_chunk_from_openai_image_generation_call_done_emits_final_image() {
    let update = update(done(&item(Some(PNG))));
    check(&update.contents, &image_json("image/png", PNG));
    for content in &update.contents {
        assert_eq!(content.raw.get::<Value>(), Some(&item(Some(PNG))));
    }
}

#[test]
fn test_parse_chunk_from_openai_image_generation_call_done_without_result() {
    let mut item = item(None);
    item["status"] = json!("failed");
    let update = update(done(&item));
    check(&update.contents, &json!(null));
    let ContentKind::ImageGenerationResult(result) = &update.contents[1].kind else {
        panic!("{update:?}")
    };
    assert_eq!(result.outputs, None);
}

#[test]
fn test_parse_chunk_from_openai_image_generation_call_done_matches_non_streaming() {
    let update = update(done(&item(Some(JPEG))));
    assert_eq!(update.contents, contents(json!([item(Some(JPEG))])));
    check(&update.contents, &image_json("image/jpeg", JPEG));
}

#[test]
fn test_parse_response_from_openai_image_generation_raw_base64() {
    let contents = contents(json!([item(Some(PNG))]));
    check(&contents, &image_json("image/png", PNG));
}

#[test]
fn test_parse_response_from_openai_image_generation_existing_data_uri() {
    let contents = contents(json!([item(Some(WEBP))]));
    check(&contents, &image_json("image/webp", WEBP));
}

#[test]
fn test_parse_response_from_openai_image_generation_format_detection() {
    let empty_webp: &[u8] = b"RIFF\x00\x00\x00\x00WEBPfake_webp_data";
    for (media_type, bytes) in [("image/jpeg", JPEG), ("image/webp", empty_webp)] {
        let contents = contents(json!([item(Some(bytes))]));
        check(&contents, &image_json(media_type, bytes));
    }
}

#[test]
fn test_parse_response_from_openai_image_generation_fallback() {
    let bytes = b"UNKNOWN_FORMATsome_binary_data";
    let contents = contents(json!([item(Some(bytes))]));
    check(&contents, &image_json("image/png", bytes));
}
