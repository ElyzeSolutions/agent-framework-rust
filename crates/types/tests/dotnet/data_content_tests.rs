//! `Contents/DataContentTests.cs`

use agent_framework_types::Content;
use serde_json::{from_value, json, to_value};

use crate::support::is_saved;

/// The other rows of .NET follow Python: `http` makes a link, and nobody checks a media type.
#[test]
fn ctor_invalid_uri_throws() {
    for uri in [
        "",
        "invalid",
        "data:text/plain;base64",
        "data:text/plain;charset;base64,aGk=",
    ] {
        assert!(Content::uri(uri, None).is_err(), "{uri}");
    }
    let broken = Content::uri("data:text/plain;base64,%%%", None).unwrap();
    assert!(broken.bytes().is_err());
}

#[test]
fn serialize_matches_expected_json() {
    let mut saved = json!({
        "type": "data",
        "uri": "data:application/octet-stream;base64,AQIDBA==",
        "media_type": "application/octet-stream",
        "additional_properties": {},
    });
    let from_uri = Content::uri("data:application/octet-stream;base64,AQIDBA==", None);
    is_saved(&from_uri.unwrap(), &saved);
    let mut from_bytes = Content::data([1, 2, 3, 4], "application/octet-stream");
    is_saved(&from_bytes, &saved);
    from_bytes.as_media_mut().unwrap().name = Some("test.bin".to_owned());
    saved["name"] = "test.bin".into();
    is_saved(&from_bytes, &saved);
}

/// Without `media_type` it stays empty, also when the address has one.
#[test]
fn deserialize_matches_expected_data() {
    let mut saved = json!({"type": "data", "uri": "data:application/octet-stream;base64,AQIDBA=="});
    let read: Content = from_value(saved.clone()).unwrap();
    assert_eq!(read.bytes().unwrap().unwrap(), [1, 2, 3, 4]);
    assert_eq!(read.media_type(), None);
    saved["media_type"] = "audio/wav".into();
    let read: Content = from_value(saved.clone()).unwrap();
    assert_eq!(read.media_type(), Some("audio/wav"));
    saved["unknown"] = "x".into();
    // A field of a newer version is kept.
    let read: Content = from_value(saved).unwrap();
    assert_eq!(to_value(read).unwrap()["unknown"], "x");
}

#[test]
fn json_deserialization_known_payload() {
    let saved = json!({
        "type": "data",
        "uri": "data:image/png;base64,AQIDBA==",
        "media_type": "image/png",
        "name": "my-image.png",
        "additional_properties": {"key": "val"},
    });
    let read: Content = from_value(saved).unwrap();
    let media = read.as_media().unwrap();
    assert_eq!(media.uri, "data:image/png;base64,AQIDBA==");
    assert_eq!(media.media_type.as_deref(), Some("image/png"));
    assert_eq!(media.name.as_deref(), Some("my-image.png"));
    assert_eq!(read.bytes().unwrap().unwrap(), [1, 2, 3, 4]);
    assert_eq!(read.additional_properties["key"], "val");
}

fn has(media_type: &str, name: &str) -> bool {
    let content = Content::data([], media_type);
    content.has_top_level_media_type(name).unwrap()
}

#[test]
fn has_media_type_prefix_returns_true() {
    for (media_type, name) in [
        ("image/gif", "image"),
        ("IMAGE/JPEG", "image"),
        ("image/vnd.microsoft.icon", "imAge"),
        ("image/svg+xml", "IMAGE"),
        ("audio/mpeg", "audio"),
        ("text/plain; charset=utf-8", "text"),
    ] {
        assert!(has(media_type, name), "{media_type} {name}");
    }
}

#[test]
fn has_media_type_prefix_returns_false() {
    for (media_type, name) in [
        ("audio/mpeg", "image"),
        ("text/css", "text/css"),
        ("text/css", "text/"),
        ("application/json", "application/json"),
        ("application/json", "app"),
    ] {
        assert!(!has(media_type, name), "{media_type} {name}");
    }
}
