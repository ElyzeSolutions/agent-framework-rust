use agent_framework_core::types::Content;
use agent_framework_media::image::ImageResponse;

use crate::support::{round_trips, usage};

fn response(contents: Vec<Content>) -> ImageResponse {
    ImageResponse {
        contents,
        ..ImageResponse::default()
    }
}

#[test]
fn json_serialization_roundtrips() {
    let mut response = response(vec![Content::data([1, 2, 3, 4], "image/png")]);
    response.usage_details = Some(usage(&[("input_token_count", 5), ("total_token_count", 9)]));
    round_trips(&response);
}

#[test]
fn json_serialization_empty_roundtrips() {
    round_trips(&ImageResponse::default());
    let empty: ImageResponse = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, ImageResponse::default());
}

#[test]
fn json_serialization_with_various_content_types_roundtrips() {
    round_trips(&response(vec![
        Content::data([1, 2, 3, 4], "image/png"),
        Content::uri("https://example.com/image.png", Some("image/png")).unwrap(),
        Content::hosted_file("file-1"),
        Content::text("Generated image description"),
    ]));
}
