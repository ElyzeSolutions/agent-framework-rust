//! Images, sound and files.

use agent_framework_core::types::{Content, HostedFile, Role};
use serde_json::{Value, json};

use crate::requests::{assistant, part, stateless};

fn sent(content: Content) -> Value {
    part(Role::USER, content).unwrap()
}

fn uri(uri: &str, media_type: &str) -> Content {
    Content::uri(uri, Some(media_type)).unwrap()
}

#[test]
fn test_hosted_file_content_preparation() {
    let file = HostedFile {
        file_id: "file_abc123".into(),
        media_type: Some("application/pdf".into()),
        name: Some("document.pdf".into()),
    };
    assert_eq!(
        sent(file.into()),
        json!({"type": "input_file", "file_id": "file_abc123"})
    );
}

#[test]
fn test_hosted_image_content_preparation() {
    let image = Content::hosted_file("file_image")
        .with_property("openai_content_type", "input_image")
        .with_property("detail", "high");
    assert_eq!(
        sent(image),
        json!({"type": "input_image", "file_id": "file_image", "detail": "high"})
    );
    let photo = HostedFile {
        file_id: "file_photo".into(),
        media_type: Some("image/jpeg".into()),
        name: Some("photo.jpg".into()),
    };
    let photo = Content::from(photo)
        .with_property("openai_content_type", "input_file")
        .with_property("filename", "photo.jpg");
    assert_eq!(
        sent(photo),
        json!({"type": "input_file", "file_id": "file_photo"})
    );
}

#[test]
fn test_explicit_input_file_overrides_image_media_type() {
    let scan = uri("data:image/jpeg;base64,abc", "image/jpeg")
        .with_property("openai_content_type", "input_file")
        .with_property("filename", "scan.jpg");
    assert_eq!(
        sent(scan),
        json!({
            "type": "input_file",
            "file_data": "data:image/jpeg;base64,abc",
            "filename": "scan.jpg",
        })
    );
}

#[test]
fn test_hosted_file_in_assistant_message_does_not_emit_input_file() {
    let input = stateless(&[assistant(vec![
        Content::text("According to the docs, the answer is X."),
        Content::hosted_file("file_abc123"),
    ])]);
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["role"], "assistant");
    let parts = input[0]["content"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["type"], "output_text");
}

#[test]
fn test_prepare_content_for_openai_image_content() {
    let image = uri("https://example.com/image.jpg", "image/jpeg")
        .with_property("detail", "high")
        .with_property("file_id", "file_123");
    assert_eq!(
        sent(image),
        json!({
            "type": "input_image",
            "image_url": "https://example.com/image.jpg",
            "detail": "high",
            "file_id": "file_123",
        })
    );
    let basic = uri("https://example.com/basic.png", "image/png");
    let with_detail = basic.clone().with_property("detail", "high");
    for (content, detail) in [(basic, "auto"), (with_detail, "high")] {
        assert_eq!(
            sent(content),
            json!({
                "type": "input_image",
                "image_url": "https://example.com/basic.png",
                "detail": detail,
            })
        );
    }
}

#[test]
fn test_prepare_content_for_openai_audio_content() {
    for (data, media_type, format) in [
        ("data:audio/wav;base64,abc123", "audio/wav", "wav"),
        ("data:audio/mp3;base64,def456", "audio/mp3", "mp3"),
        ("data:audio/mpeg;base64,ghi789", "audio/mpeg", "mp3"),
        (
            "data:audio/mpeg;base64,jkl012",
            "Audio/MPEG; codecs=mpeg-3",
            "mp3",
        ),
    ] {
        assert_eq!(
            sent(uri(data, media_type)),
            json!({"type": "input_audio", "input_audio": {"data": data, "format": format}})
        );
    }
}

#[test]
fn test_prepare_content_for_openai_non_mp3_mpeg_audio_is_unsupported() {
    for media_type in ["audio/mpegurl", "audio/mpeg4-generic"] {
        let sound = uri(&format!("data:{media_type};base64,abc123"), media_type);
        assert_eq!(part(Role::USER, sound), None);
    }
}

#[test]
fn test_prepare_content_for_openai_unsupported_content() {
    for (address, media_type) in [
        ("data:audio/ogg;base64,ghi789", "audio/ogg"),
        ("https://example.com/document.txt", "text/plain"),
    ] {
        assert_eq!(part(Role::USER, uri(address, media_type)), None);
    }
}
