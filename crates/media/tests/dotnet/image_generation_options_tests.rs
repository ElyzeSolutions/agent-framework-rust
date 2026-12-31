use agent_framework_media::image::{ImageFormat, ImageOptions, ImageSize};

use crate::support::{extra, round_trips};

#[test]
fn json_serialization_roundtrips() {
    round_trips(&ImageOptions::default());
    round_trips(&ImageOptions {
        model: Some("modelId".to_owned()),
        count: Some(5),
        size: Some(ImageSize::new(1024, 768)),
        media_type: Some("image/png".to_owned()),
        format: Some(ImageFormat::Data),
        extra: extra(),
    });
}

#[test]
fn image_generation_response_format_json_serialization_roundtrips() {
    for (format, name) in [
        (ImageFormat::Uri, "\"uri\""),
        (ImageFormat::Data, "\"data\""),
        (ImageFormat::Hosted, "\"hosted\""),
    ] {
        round_trips(&format);
        assert_eq!(serde_json::to_string(&format).unwrap(), name);
    }
}
