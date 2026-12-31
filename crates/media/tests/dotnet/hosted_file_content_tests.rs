//! `HostedFileContentTests.cs`, for what the provider knows about a file.

use agent_framework_media::files::FileInfo;
use serde_json::{Value, json};

/// The JSON of the file, and that nothing is lost on the way back.
fn saved(file: &FileInfo) -> Value {
    let json = serde_json::to_value(file).unwrap();
    let read: FileInfo = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(read, *file);
    json
}

/// The property is not in the JSON before it is set.
fn has_only(name: &str, file: &FileInfo, wanted: Value) {
    let empty = FileInfo::new("id123");
    assert_eq!(saved(&empty), json!({"id": "id123"}));
    let mut all = json!({"id": "id123"});
    all[name] = wanted;
    assert_eq!(saved(file), all);
}

#[test]
fn size_in_bytes_roundtrips() {
    let file = FileInfo {
        size: Some(12345),
        ..FileInfo::new("id123")
    };
    has_only("size", &file, json!(12345));
}

#[test]
fn created_at_roundtrips() {
    let time = "2026-03-01T10:20:30+00:00";
    let file = FileInfo {
        created_at: Some(time.to_owned()),
        ..FileInfo::new("id123")
    };
    has_only("created_at", &file, json!(time));
}

#[test]
fn purpose_roundtrips() {
    let file = FileInfo {
        purpose: Some("assistants".to_owned()),
        ..FileInfo::new("id123")
    };
    has_only("purpose", &file, json!("assistants"));
}

#[test]
fn scope_roundtrips() {
    let file = FileInfo {
        scope: Some("container-1".to_owned()),
        ..FileInfo::new("id123")
    };
    has_only("scope", &file, json!("container-1"));
}

#[test]
fn serialization_includes_experimental_properties() {
    let file = FileInfo {
        name: Some("test.txt".to_owned()),
        media_type: Some("text/plain".to_owned()),
        size: Some(1024),
        created_at: Some("2026-03-01T10:20:30+00:00".to_owned()),
        purpose: Some("fine-tune".to_owned()),
        scope: Some("container-1".to_owned()),
        ..FileInfo::new("file123")
    };
    let wanted = json!({
        "id": "file123",
        "name": "test.txt",
        "media_type": "text/plain",
        "size": 1024,
        "created_at": "2026-03-01T10:20:30+00:00",
        "purpose": "fine-tune",
        "scope": "container-1",
    });
    assert_eq!(saved(&file), wanted);
}
