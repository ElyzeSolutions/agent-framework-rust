//! Images and other files in a message of a person.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, ContentKind, ErrorKind, MediaContent, Message, Role};
use serde_json::json;

use crate::service::{messages, prepare};

/// A content that no function of the framework makes, but that saved data can have.
fn data(uri: &str, media_type: &str) -> Content {
    Content::new(ContentKind::Data(MediaContent {
        uri: uri.to_owned(),
        media_type: Some(media_type.to_owned()),
        ..MediaContent::default()
    }))
}

fn assert_refused(contents: Vec<Content>) {
    let messages = vec![Message::new(Role::USER, contents)];
    let error = prepare(messages, ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
}

#[test]
fn test_cmc_with_data_content_type() {
    let image = Content::data(b"\x89PNG\r\n\x1a\n", "image/png");
    let sent = messages(vec![Message::new(Role::USER, vec![image])]);
    let expected = json!({"role": "user", "content": "", "images": ["iVBORw0KGgo="]});
    assert_eq!(sent, [expected]);
}

#[test]
fn test_cmc_rejects_invalid_image_data_uri() {
    for uri in [
        "data:image/png,/tmp/image.png",
        "data:image/png;base64,/tmp/image.png",
        r"data:image/png;base64,C:\temp\image.png",
        r"data:image/png;base64,\\server\share\image.png",
        "data:image/png;base64,../image.png",
        "data:image/png;base64,",
        "data:text/plain;base64,aGVsbG8=",
    ] {
        assert_refused(vec![data(uri, "image/png")]);
    }
}

/// The text looks like a path. It goes to the server as data, and no file is read.
#[test]
fn test_cmc_treats_base64_shaped_path_as_inline_bytes() {
    let image = data("data:image/png;base64,////tmpx", "image/png");
    let sent = messages(vec![Message::new(Role::USER, vec![image])]);
    assert_eq!(sent[0]["images"], json!(["////tmpx"]));
}

#[test]
fn test_cmc_with_invalid_data_content_media_type() {
    assert_refused(vec![data("data:audio/mp3;base64,xyz", "audio/mp3")]);
}

#[test]
fn test_cmc_with_image_and_non_image_data_content() {
    let image = Content::data(b"image", "image/png");
    assert_refused(vec![image, Content::data(b"text", "application/pdf")]);
}

#[test]
fn test_cmc_with_invalid_content_type() {
    let address = "http://example.com/image.png";
    assert_refused(vec![Content::uri(address, Some("image/png")).unwrap()]);
}
