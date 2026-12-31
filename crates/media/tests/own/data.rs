use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_media::image::ImageOptions;
use agent_framework_media::{FileData, ServiceInfo, extension_of, media_type_of};
use serde_json::json;

#[test]
fn the_first_bytes_say_the_media_type_and_a_known_ending_wins() {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\0";
    let file = FileData::new(&png[..]);
    assert_eq!(file.media_type.as_deref(), Some("image/png"));
    let file = file.with_name("picture.unknown");
    assert_eq!(file.media_type.as_deref(), Some("image/png"));
    let file = file.with_name("table.csv");
    assert_eq!(file.media_type.as_deref(), Some("text/csv"));
}

#[test]
fn an_address_has_no_bytes_to_upload() {
    let content = Content::uri("https://example.com/a.png", Some("image/png")).unwrap();
    let error = FileData::from_content(&content).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[test]
fn each_media_type_has_an_ending_that_leads_back_to_it() {
    for name in ["report.PDF", "a.b.jpeg", "x.mp3", "x.md"] {
        let media_type = media_type_of(name).unwrap();
        let ending = extension_of(media_type).unwrap();
        assert_eq!(media_type_of(&format!("x.{ending}")), Some(media_type));
    }
    assert_eq!(media_type_of("pdf"), None);
    assert_eq!(media_type_of(""), None);
    assert_eq!(extension_of(""), None);
}

#[test]
fn debug_shows_no_secret() {
    let options = ImageOptions {
        extra: serde_json::from_value(json!({"extra_headers": {"x-key": "s3cret"}})).unwrap(),
        ..ImageOptions::default()
    };
    let info = ServiceInfo {
        url: Some("https://user:s3cret@example.com/v1?key=s3cret".to_owned()),
        ..ServiceInfo::default()
    };
    let file = FileData::new("s3cret").with_name("a.txt");
    let shown = format!("{options:?} {info:?} {file:?}");
    assert!(!shown.contains("s3cret"), "{shown}");
    assert!(shown.contains("extra_headers"), "{shown}");
}
