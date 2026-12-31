//! Which addresses a caller may attach.

use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{Disallowed, UriPolicy};
use agent_framework_foundry_hosting_responses::InputFilter;
use serde_json::{Value, json};

use super::{message, request};

const FILE: &str = "data:application/pdf;base64,JVBERg==";

fn image(address: &str) -> Value {
    message(
        "user",
        json!([{"type": "input_image", "image_url": address}]),
    )
}

/// The address of the first content after the filter.
fn read(item: Value, filter: &InputFilter) -> Result<Option<String>> {
    let messages = request(&[item]).input_messages(filter)?;
    let content = messages.first().map(|it| json!(it.contents[0]));
    Ok(content.map(|it| it["uri"].as_str().unwrap().to_owned()))
}

fn assert_refused(item: Value, filter: &InputFilter, field: &str) {
    let error = read(item, filter).unwrap_err();
    assert!(error.message().contains(field), "{error}");
}

fn only(schemes: &[&str]) -> InputFilter {
    InputFilter::default().uris(UriPolicy::only(schemes.iter().copied()).unwrap())
}

fn allows(address: &str, scheme: &str) -> bool {
    let policy = UriPolicy::only([scheme]).unwrap();
    policy
        .check_items(vec![image(address)], Disallowed::Refuse)
        .is_ok()
}

#[test]
fn test_input_messages_allow_default_uri_schemes() {
    for address in [
        "https://example.com/image.png",
        "HtTpS://example.com/image.png",
        "file:///invocator/files/image.png",
        "data:image/png;base64,cG5n",
    ] {
        let uri = read(image(address), &InputFilter::default()).unwrap();
        assert_eq!(uri.as_deref(), Some(address));
    }
}

#[test]
fn test_input_messages_reject_whitespace_and_control_characters() {
    let others = [
        '\u{7f}', '\u{85}', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2028}', '\u{2029}', '\u{202f}',
        '\u{205f}', '\u{3000}',
    ];
    for letter in ('\0'..='\u{20}').chain(others) {
        for start in ["https://example.com/", "data:image/png;base64,"] {
            let address = format!("{start}cG{letter}5n");
            assert_refused(image(&address), &InputFilter::default(), "image_url");
        }
    }
}

/// A long wrong address costs nothing: it is refused before anybody reads it.
#[test]
fn test_uri_validation_rejects_oversized_scheme_before_scanning() {
    let address = format!("{}://example.com/image.png", "a".repeat(16 << 20));
    assert!(!allows(&address, "https"));
}

#[test]
fn test_uri_validation_rejects_unsupported_and_oversized_uris_before_url_parser() {
    assert!(!allows("gs://bucket/file.pdf", "https"));
    let address = format!("https://example.com/{}", "x".repeat(100_000));
    assert!(!allows(&address, "https"));
}

#[test]
fn test_uri_validation_non_data_length_boundary() {
    let start = "https://example.com/";
    for (length, is_allowed) in [(8192, true), (8193, false)] {
        let address = format!("{start}{}", "a".repeat(length - start.len()));
        assert_eq!(allows(&address, "https"), is_allowed);
    }
}

#[test]
fn test_uri_validation_keeps_large_inline_data_exempt_from_url_length_limit() {
    let address = format!("data:image/png;base64,{}", "a".repeat(8193));
    assert!(allows(&address, "data"));
}

#[test]
fn test_input_messages_can_override_allowed_uri_schemes() {
    let address = "gs://bucket/image.png";
    assert_refused(image(address), &InputFilter::default(), "image_url");
    let all = InputFilter::default().uris(UriPolicy::unchecked());
    for filter in [only(&["gs"]), all] {
        assert_eq!(
            read(image(address), &filter).unwrap().as_deref(),
            Some(address)
        );
    }
}

#[test]
fn test_input_messages_validate_computer_screenshot_uris() {
    let output = json!({"type": "computer_screenshot", "image_url": "gs://bucket/screenshot.png"});
    let item = json!({"type": "computer_call_output", "call_id": "call_1", "output": output});
    assert_refused(item, &InputFilter::default(), "image_url");
}

#[test]
fn test_file_data_requires_data_in_the_allowed_uri_schemes() {
    let file = message("user", json!([{"type": "input_file", "file_data": FILE}]));
    for schemes in [&[][..], &["https"]] {
        assert_refused(file.clone(), &only(schemes), "file_data");
        let filter = only(schemes).remove_others();
        assert_eq!(read(file.clone(), &filter).unwrap(), None);
    }
    let uri = read(file, &only(&["data"])).unwrap().unwrap();
    assert!(uri.starts_with("data:"));
}
