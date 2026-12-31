//! `packages/a2a/tests/test_utils.py`.

use agent_framework_a2a::base64_of;

fn refuses(uri: &str) {
    let error = base64_of(uri).unwrap_err();
    assert!(
        error.message().starts_with("Invalid data URI format"),
        "{uri}"
    );
}

#[test]
fn test_get_uri_data_valid() {
    let image = "iVBORw0KGgoAAAANSUhEUgfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
    for (head, data) in [
        ("text/plain", "SGVsbG8sIFdvcmxkIQ=="),
        ("image/png", image),
        ("application/octet-stream", "AQIDBA=="),
        ("text/plain;charset=utf-8", "SGVsbG8sIFdvcmxkIQ=="),
        (
            "text/plain;charset=utf-8;name=hello.txt",
            "SGVsbG8sIFdvcmxkIQ==",
        ),
    ] {
        assert_eq!(
            base64_of(&format!("data:{head};base64,{data}")).unwrap(),
            data
        );
    }
}

#[test]
fn test_get_uri_data_empty_payload() {
    for uri in [
        "data:application/octet-stream;base64,",
        "data:text/plain;charset=utf-8;base64,",
    ] {
        assert_eq!(base64_of(uri).unwrap(), "");
    }
}

#[test]
fn test_get_uri_data_invalid_format() {
    for uri in [
        "not-a-uri",
        "http://example.com",
        "data:text/plain;SGVsbG8sIFdvcmxkIQ==",
        "data:base64,SGVsbG8sIFdvcmxkIQ==",
        "data:text/plain;foo;base64,SGVsbG8sIFdvcmxkIQ==",
        "data:text/plain;base64;base64,SGVsbG8sIFdvcmxkIQ==",
        "data:text/plain;base64,SGVsbG8sIFdvcmxkIQ== extra",
        "data:text/plain;base64,SGVsbG8sIFdvcmxkIQ==\n",
    ] {
        refuses(uri);
    }
}

#[test]
fn test_get_uri_data_empty() {
    refuses("");
}
