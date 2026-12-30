//! Marks for the prompt cache of the service.

use agent_framework_core::types::{Content, Role};
use serde_json::{Value, json};

use crate::requests::part;

/// The part for a content with a mark.
fn marked(content: Content) -> Value {
    let mark = json!({"mode": "explicit"});
    let part = part(
        Role::USER,
        content.with_property("prompt_cache_breakpoint", mark.clone()),
    );
    let part = part.unwrap();
    assert_eq!(part["prompt_cache_breakpoint"], mark);
    part
}

#[test]
fn test_prepare_messages_for_openai_text_prompt_cache_breakpoint() {
    let text = Content::text("This is a stable prefix that should be cached.");
    assert_eq!(marked(text)["type"], "input_text");
}

#[test]
fn test_prepare_content_for_openai_image_prompt_cache_breakpoint() {
    let image = Content::uri("https://example.com/x.png", Some("image/png")).unwrap();
    assert_eq!(marked(image)["type"], "input_image");
}

#[test]
fn test_prepare_content_for_openai_file_prompt_cache_breakpoint() {
    let uri = "data:application/pdf;base64,AAAA";
    let file = Content::uri(uri, Some("application/pdf")).unwrap();
    assert_eq!(marked(file)["type"], "input_file");
}

#[test]
fn test_prepare_content_for_openai_no_prompt_cache_breakpoint_by_default() {
    let part = part(Role::USER, Content::text("hello")).unwrap();
    assert_eq!(part, json!({"type": "input_text", "text": "hello"}));
}
