//! `Contents/HostedFileContentTests.cs`

use agent_framework_types::{Content, HostedFile};
use serde_json::json;

use crate::support::is_content;

#[test]
fn has_top_level_media_type_returns_expected() {
    for (media_type, name, expected) in [
        ("image/gif", "image", true),
        ("IMAGE/JPEG", "image", true),
        ("image/vnd.microsoft.icon", "imAge", true),
        ("audio/mpeg", "image", false),
        ("audio/mpeg", "audio/mpeg", false),
        ("audio/mpeg", "audio/", false),
    ] {
        let file = Content::from(HostedFile {
            file_id: "id".to_owned(),
            media_type: Some(media_type.to_owned()),
            name: None,
        });
        let found = file.has_top_level_media_type(name).unwrap();
        assert_eq!(found, expected, "{media_type} {name}");
    }
}

/// Python has no size, date, purpose and scope here.
#[test]
fn json_deserialization_known_payload() {
    let file = HostedFile {
        file_id: "file-abc123".to_owned(),
        media_type: Some("application/pdf".to_owned()),
        name: Some("document.pdf".to_owned()),
    };
    let saved = json!({
        "type": "hosted_file",
        "file_id": "file-abc123",
        "media_type": "application/pdf",
        "name": "document.pdf",
    });
    is_content(file.into(), saved);
}
