//! Images, sound and files.

use agent_framework_core::types::{Content, Message};
use serde_json::{Value, json};

use crate::completions::{part, write};
use crate::requests::{NOTHING, user};

fn uri(uri: &str, media_type: &str) -> Content {
    Content::uri(uri, Some(media_type)).unwrap()
}

fn sent(content: Content) -> Value {
    part(content).unwrap()
}

#[test]
fn test_prepare_content_for_openai_data_content_image() {
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
    assert_eq!(
        sent(uri(png, "image/png")),
        json!({"type": "image_url", "image_url": {"url": png}})
    );
    let text = uri("data:text/plain;base64,SGVsbG8gV29ybGQ=", "text/plain");
    assert_eq!(part(text), None);

    let wav = "UklGRjBEAABXQVZFZm10IBAAAAABAAEAQB8AAEAfAAABAAgAZGF0YQwEAAAAAAAAAAAA";
    let mp3 = "//uQAAAAWGluZwAAAA8AAAACAAACcQ==";
    let cases = [
        ("audio/wav", "audio/wav", wav, "wav"),
        ("audio/mp3", "audio/mp3", mp3, "mp3"),
        ("audio/mpeg", "audio/mpeg", mp3, "mp3"),
        ("audio/mpeg", "Audio/MPEG; codecs=mpeg-3", mp3, "mp3"),
    ];
    for (in_uri, media_type, data, format) in cases {
        let sound = uri(&format!("data:{in_uri};base64,{data}"), media_type);
        let expected = json!({"data": data, "format": format});
        assert_eq!(
            sent(sound),
            json!({"type": "input_audio", "input_audio": expected})
        );
    }
    let ogg = uri("data:audio/ogg;base64,abc123", "audio/ogg");
    assert_eq!(part(ogg), None);
}

#[test]
fn test_prepare_content_for_openai_non_mp3_mpeg_audio_is_unsupported() {
    for media_type in ["audio/mpegurl", "audio/mpeg4-generic"] {
        let sound = uri(&format!("data:{media_type};base64,abc123"), media_type);
        assert_eq!(part(sound), None);
    }
}

#[test]
fn test_prepare_message_for_openai_omits_unsupported_content() {
    let unsupported = || uri("data:text/plain;base64,SGVsbG8=", "text/plain");
    let both = user(vec![unsupported(), Content::text("supported")]);
    assert_eq!(
        write(both),
        [json!({"role": "user", "content": "supported"})]
    );
    assert_eq!(write(user(vec![unsupported()])), NOTHING);
}

#[test]
fn test_prepare_content_for_openai_image_url_detail() {
    let image = "https://example.com/image.png";
    let data = "data:image/png;base64,iVBORw0KGgo";
    let cases = [
        (image, json!("high")),
        (image, json!("low")),
        (image, json!("auto")),
        (image, json!("ultra")),
        (data, json!("high")),
    ];
    for (url, detail) in cases {
        let content = uri(url, "image/png").with_property("detail", detail.clone());
        let expected = json!({"url": url, "detail": detail});
        assert_eq!(
            sent(content),
            json!({"type": "image_url", "image_url": expected})
        );
    }
    let expected = json!({"type": "image_url", "image_url": {"url": image}});
    assert_eq!(sent(uri(image, "image/png")), expected);
    let number = uri(image, "image/png").with_property("detail", 123);
    assert_eq!(sent(number), expected);
}

#[test]
fn test_prepare_content_for_openai_document_file_mapping() {
    let cases = [
        ("application/pdf", "report.pdf", "JVBERi0xLjQ="),
        ("application/json", "data.json", "eyJrZXkiOiJ2YWx1ZSJ9"),
        (
            "application/xml",
            "config.xml",
            "PD94bWwgdmVyc2lvbj0iMS4wIj8+",
        ),
        ("application/octet-stream", "binary.bin", "AQIDBAUGBwgJCg=="),
    ];
    for (media_type, name, data) in cases {
        let data = format!("data:{media_type};base64,{data}");
        let file = uri(&data, media_type);
        let without = json!({"type": "file", "file": {"file_data": data}});
        assert_eq!(sent(file.clone()), without);
        let no_name = file.clone().with_property("filename", Value::Null);
        assert_eq!(sent(no_name), without);
        let expected = json!({"file_data": data, "filename": name});
        assert_eq!(
            sent(file.with_property("filename", name)),
            json!({"type": "file", "file": expected})
        );
    }
}

#[test]
fn test_prepare_user_message_multimodal_content_remains_list() {
    let sent = write(user(vec![
        Content::text("What's in this image?"),
        uri("https://example.com/image.png", "image/png"),
    ]));
    assert!(sent.iter().any(|it| it["content"].is_array()), "{sent:?}");
}

#[test]
fn test_prepare_user_message_text_content_is_string() {
    let expected = json!({"role": "user", "content": "Hello"});
    assert_eq!(write(Message::user("Hello")), [expected]);
}
