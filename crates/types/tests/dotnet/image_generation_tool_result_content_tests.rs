//! `Contents/ImageGenerationToolResultContentTests.cs`

use agent_framework_types::{Content, ContentKind};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

const LINK: &str = "http://example.com/image.png";

fn saved() -> Value {
    json!({
        "type": "image_generation_tool_result",
        "image_id": "img-call1",
        "outputs": [
            {"type": "uri", "uri": LINK, "media_type": "image/png", "additional_properties": {}},
            {"type": "data", "uri": "data:image/jpeg;base64,AQID", "media_type": "image/jpeg",
                "additional_properties": {}},
        ],
    })
}

#[test]
fn serialization_roundtrips() {
    let outputs = vec![
        Content::uri(LINK, Some("image/png")).unwrap(),
        Content::data([1, 2, 3], "image/jpeg"),
    ];
    is_content(
        Content::image_generation_result("img-call1", outputs),
        saved(),
    );
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    let ContentKind::ImageGenerationResult(result) = &read.kind else {
        panic!("another kind: {read:?}");
    };
    assert_eq!(result.image_id.as_deref(), Some("img-call1"));
    let outputs = result.outputs.clone().unwrap().into_contents();
    let kinds: Vec<_> = outputs
        .iter()
        .map(|output| (output.type_name(), output.media_type().unwrap()))
        .collect();
    assert_eq!(kinds, [("uri", "image/png"), ("data", "image/jpeg")]);
    assert_eq!(outputs[0].as_media().unwrap().uri, LINK);
    assert_eq!(outputs[1].bytes().unwrap().unwrap(), [1, 2, 3]);
}
