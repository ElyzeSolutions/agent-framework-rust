//! Files: bytes, addresses, files at the provider, and their media types.

use agent_framework_types::{
    Content, ContentKind, ErrorKind, HostedFile, MediaContent, detect_media_type,
    detect_media_type_of_base64, detect_media_type_of_data_uri,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake_data";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0fake_data";

/// A `uri` part without the checks of [`Content::uri`], as saved data can hold it.
fn unchecked(uri: &str, media_type: Option<&str>) -> Content {
    Content::new(ContentKind::Uri(MediaContent {
        uri: uri.into(),
        media_type: media_type.map(Into::into),
        ..MediaContent::default()
    }))
}

fn uri(content: &Content) -> &str {
    &content.as_media().unwrap().uri
}

#[test]
fn test_data_content_bytes() {
    let content = Content::data(b"test", "application/octet-stream").with_property("version", 1);
    assert_eq!(content.type_name(), "data");
    assert_eq!(
        uri(&content),
        "data:application/octet-stream;base64,dGVzdA=="
    );
    assert_eq!(content.media_type(), Some("application/octet-stream"));
    assert!(content.has_top_level_media_type("application").unwrap());
    assert!(!content.has_top_level_media_type("image").unwrap());
    assert_eq!(content.additional_properties["version"], 1);
}

#[test]
fn test_data_content_uri() {
    let address = "data:application/octet-stream;base64,dGVzdA==";
    let content = Content::uri(address, Some("application/octet-stream"))
        .unwrap()
        .with_property("version", 1);
    assert_eq!(content.type_name(), "data");
    assert_eq!(uri(&content), address);
    assert_eq!(content.media_type(), Some("application/octet-stream"));
    assert!(content.has_top_level_media_type("application").unwrap());
    assert_eq!(content.additional_properties["version"], 1);
}

#[test]
fn test_data_content_invalid() {
    let error = Content::uri("invalid_uri", Some("text/plain")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
}

#[test]
fn test_data_content_empty() {
    let content = Content::data(b"", "application/octet-stream");
    assert_eq!(uri(&content), "data:application/octet-stream;base64,");
    assert_eq!(content.media_type(), Some("application/octet-stream"));
    assert_eq!(content.bytes().unwrap(), Some(Vec::new()));
}

#[test]
fn test_data_content_detect_image_format_from_base64() {
    let of_base64 = |data: &[u8]| detect_media_type_of_base64(&STANDARD.encode(data)).unwrap();
    assert_eq!(detect_media_type(PNG), Some("image/png"));
    assert_eq!(of_base64(PNG), Some("image/png"));
    assert_eq!(detect_media_type(JPEG), Some("image/jpeg"));
    assert_eq!(of_base64(JPEG), Some("image/jpeg"));
    assert_eq!(of_base64(b"RIFF1234WEBPfake_data"), Some("image/webp"));
    assert_eq!(of_base64(b"GIF89afake_data"), Some("image/gif"));

    let unknown = b"UNKNOWN_FORMAT";
    assert_eq!(of_base64(unknown), None);
    let address = format!(
        "data:application/octet-stream;base64,{}",
        STANDARD.encode(unknown)
    );
    assert_eq!(detect_media_type_of_data_uri(&address).unwrap(), None);
    assert_eq!(detect_media_type(unknown), None);

    let error = detect_media_type_of_base64("invalid_base64!").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(error.message(), "Invalid base64 data provided.");
}

#[test]
fn test_detect_media_type_from_base64_rejects_malformed_data_uri() {
    for (address, message) in [
        (
            "data:text/plain,hello",
            "Data URI must use base64 encoding.",
        ),
        ("data:image/png;base64", "Invalid data URI format."),
        ("not-a-data-uri", "Invalid data URI format."),
    ] {
        let error = detect_media_type_of_data_uri(address).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(error.message(), message);
    }
}

#[test]
fn test_data_content_create_data_uri_from_base64() {
    for (data, media_type) in [(PNG, "image/png"), (JPEG, "image/jpeg")] {
        let content = Content::data(data, detect_media_type(data).unwrap());
        let expected = format!("data:{media_type};base64,{}", STANDARD.encode(data));
        assert_eq!(uri(&content), expected);
        assert_eq!(content.media_type(), Some(media_type));
    }
}

#[test]
fn test_uri_content() {
    let content = Content::uri("http://example.com", Some("image/jpg"))
        .unwrap()
        .with_property("version", 1);
    assert_eq!(content.type_name(), "uri");
    assert_eq!(uri(&content), "http://example.com");
    assert_eq!(content.media_type(), Some("image/jpg"));
    assert!(content.has_top_level_media_type("image").unwrap());
    assert!(!content.has_top_level_media_type("application").unwrap());
    assert_eq!(content.additional_properties["version"], 1);
}

fn hosted_file(content: &Content) -> &HostedFile {
    let ContentKind::HostedFile(file) = &content.kind else {
        panic!("{content:?}")
    };
    file
}

#[test]
fn test_hosted_file_content() {
    let content = Content::hosted_file("file-123").with_property("version", 1);
    assert_eq!(content.type_name(), "hosted_file");
    assert_eq!(hosted_file(&content).file_id, "file-123");
    assert_eq!(content.additional_properties["version"], 1);
}

#[test]
fn test_hosted_file_content_minimal() {
    let content = Content::hosted_file("file-456");
    assert_eq!(content.type_name(), "hosted_file");
    assert_eq!(hosted_file(&content).file_id, "file-456");
    assert!(content.additional_properties.is_empty());
    assert!(content.raw.is_empty());
}

#[test]
fn test_hosted_file_content_optional_fields() {
    let content = Content::from(HostedFile {
        file_id: "file-789".into(),
        media_type: Some("image/png".into()),
        name: Some("plot.png".into()),
    });
    assert_eq!(content.media_type(), Some("image/png"));
    assert_eq!(hosted_file(&content).name.as_deref(), Some("plot.png"));
    assert!(content.has_top_level_media_type("image").unwrap());
    assert!(!content.has_top_level_media_type("application").unwrap());
}

fn vector_store_id(content: &Content) -> &str {
    let ContentKind::HostedVectorStore(store) = &content.kind else {
        panic!("{content:?}")
    };
    &store.vector_store_id
}

#[test]
fn test_hosted_vector_store_content() {
    let content = Content::hosted_vector_store("vs-789").with_property("version", 1);
    assert_eq!(content.type_name(), "hosted_vector_store");
    assert_eq!(vector_store_id(&content), "vs-789");
    assert_eq!(content.additional_properties["version"], 1);
}

#[test]
fn test_hosted_vector_store_content_minimal() {
    let content = Content::hosted_vector_store("vs-101112");
    assert_eq!(content.type_name(), "hosted_vector_store");
    assert_eq!(vector_store_id(&content), "vs-101112");
    assert!(content.additional_properties.is_empty());
    assert!(content.raw.is_empty());
}

#[test]
fn test_content_has_top_level_media_type() {
    let image = unchecked("https://example.com/image.png", Some("image/png"));
    assert!(image.has_top_level_media_type("image").unwrap());
    assert!(image.has_top_level_media_type("IMAGE").unwrap());
    assert!(!image.has_top_level_media_type("audio").unwrap());
}

#[test]
fn test_content_has_top_level_media_type_no_slash() {
    let content = Content::new(ContentKind::Data(MediaContent {
        media_type: Some("text".into()),
        ..MediaContent::default()
    }));
    assert!(content.has_top_level_media_type("text").unwrap());
}

#[test]
fn test_content_has_top_level_media_type_raises_without_media_type() {
    let error = Content::text("hello")
        .has_top_level_media_type("text")
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
    assert_eq!(error.message(), "no media_type found");
}

#[test]
fn test_get_data_bytes_as_str_non_data_uri() {
    let content = unchecked("https://example.com/image.png", None);
    assert_eq!(content.base64_data().unwrap(), None);
}

fn assert_not_base64(content: &Content) {
    let error = content.base64_data().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
    assert!(error.message().contains("base64 encoding"), "{error}");
}

#[test]
fn test_get_data_bytes_as_str_no_base64() {
    assert_not_base64(&unchecked("data:text/plain,hello", None));
}

#[test]
fn test_get_data_bytes_as_str_valid() {
    let content = unchecked("data:text/plain;base64,aGVsbG8=", None);
    assert_eq!(content.base64_data().unwrap(), Some("aGVsbG8="));
}

#[test]
fn test_get_data_bytes_decodes_base64() {
    let data = STANDARD.encode(b"hello world");
    let content = unchecked(&format!("data:text/plain;base64,{data}"), None);
    assert_eq!(content.bytes().unwrap(), Some(b"hello world".to_vec()));
}

#[test]
fn test_get_data_bytes_invalid_base64() {
    let content = unchecked("data:text/plain;base64,!!invalid!!", None);
    let error = content.bytes().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
    assert!(error.message().contains("Failed to decode"), "{error}");
}

#[test]
fn test_get_data_bytes_as_str_ignores_base64_marker_inside_the_payload() {
    assert_not_base64(&Content::uri("data:text/plain,a;base64,QUJD", None).unwrap());
}

#[test]
fn test_data_uri_readers_agree_on_the_base64_marker() {
    let png = STANDARD.encode([b"\x89PNG\r\n\x1a\n".as_slice(), &[0; 16]].concat());
    let address = format!("data:image/png;charset=utf-8;base64,{png}");
    let content = Content::uri(address.as_str(), None).unwrap();
    assert_eq!(content.media_type(), Some("image/png"));
    assert_eq!(content.base64_data().unwrap(), Some(png.as_str()));
    let detected = detect_media_type_of_data_uri(&address).unwrap();
    assert_eq!(detected, Some("image/png"));

    let in_payload = format!("data:image/png,x;base64,{png}");
    let error = detect_media_type_of_data_uri(&in_payload).unwrap_err();
    assert_eq!(error.message(), "Data URI must use base64 encoding.");
}

#[test]
fn test_validate_uri_known_scheme() {
    let content = Content::uri("https://example.com/file.txt", Some("text/plain")).unwrap();
    assert_eq!(uri(&content), "https://example.com/file.txt");
}

#[test]
fn test_validate_uri_data_uri() {
    let address = format!("data:text/plain;base64,{}", STANDARD.encode(b"test"));
    let content = Content::uri(address.as_str(), None).unwrap();
    assert_eq!(uri(&content), address);
}
