use super::*;

#[test]
fn test_convert_agui_content_unknown_source_type_fallback() {
    let part = json!({"type": "image", "source": {"type": "custom", "url": "https://example.com/img.png"}});
    let result = medium(&part);
    assert!(!result.is_null());
    assert_eq!(result["uri"], "https://example.com/img.png");
}

#[test]
fn test_convert_agui_content_rejects_unsafe_uri_schemes() {
    for uri in [
        json!("file:///etc/passwd"),
        json!("ftp://example.com/file"),
        json!("custom://resource"),
        json!("/relative"),
    ] {
        raises(
            try_medium(&json!({"type": "image", "source": {"type": "url", "url": uri}})),
            "Unsupported AG-UI multimodal URI scheme",
        );
    }
}

#[test]
fn test_convert_agui_content_rejects_malformed_uri() {
    raises(
        try_medium(&json!({"type": "image", "source": {"type": "url", "url": "http://[::1"}})),
        "Invalid AG-UI multimodal URI",
    );
}

#[test]
fn test_convert_agui_content_data_uri_prefix() {
    let part = json!({
        "type": "image",
        "source": {"type": "base64", "data": "data:image/png;base64,abc", "mimeType": "image/png"},
    });
    let result = medium(&part);
    assert!(!result.is_null());
    assert_eq!(result["uri"], "data:image/png;base64,abc");
}

#[test]
fn test_convert_agui_content_rejects_unresolved_binary_id() {
    for part in [
        json!({"type": "image", "source": {"type": "id", "id": "file123"}}),
        json!({"type": "image", "source": {"type": "file", "id": "file123"}}),
        json!({"type": "image", "id": "file123"}),
    ] {
        raises(
            try_read(&json!([{"role": "user", "content": [part]}])),
            "Unresolved AG-UI multimodal binary references",
        );
    }
}

#[test]
fn test_convert_agui_content_string_items_in_list() {
    let result = contents(&json!(["hello", "world"]));
    assert_eq!(len(&result), 2);
    assert_eq!(result[0]["text"], "hello");
    assert_eq!(result[1]["text"], "world");
}

#[test]
fn test_convert_agui_content_non_dict_non_str_items() {
    let result = contents(&json!([123, null]));
    assert_eq!(len(&result), 2);
    assert_eq!(result[0]["text"], "123");
    assert_eq!(result[1]["text"], "None");
}

#[test]
fn test_convert_agui_content_unknown_part_type_with_text() {
    let result = contents(&json!([{"type": "widget", "text": "hi"}]));
    assert_eq!(len(&result), 1);
    assert_eq!(result[0]["text"], "hi");
}

#[test]
fn test_convert_agui_content_unknown_part_type_without_text() {
    let result = contents(&json!([{"type": "widget", "data": 42}]));
    assert_eq!(len(&result), 1);
    assert!(has(&result[0]["text"], "widget"));
}

#[test]
fn test_convert_agui_content_none() {
    let result = contents(&Value::Null);
    assert_eq!(result, json!([]));
}

#[test]
fn test_convert_agui_content_non_str_non_list_non_none() {
    let result = contents(&json!(42));
    assert_eq!(len(&result), 1);
    assert_eq!(result[0]["text"], "42");
}

#[test]
fn test_snapshot_input_image_to_binary() {
    let result = store(&json!([{
        "role": "user",
        "content": [{
            "type": "input_image",
            "source": {"type": "url", "url": "https://example.com/img.png"},
        }],
    }]));
    assert!(result[0]["content"].is_array());
    assert_eq!(result[0]["content"][0]["type"], "binary");
}

#[test]
fn test_convert_content_input_image_is_media_not_text() {
    let result = contents(&json!([
        {
            "type": "input_image",
            "source": {"type": "url", "url": "https://example.com/img.png"},
        },
        {"type": "input_text", "text": "what is this?"},
    ]));
    assert_eq!(result[0]["type"], "uri");
    assert_eq!(result[0]["uri"], "https://example.com/img.png");
    assert_eq!(result[0]["media_type"], "image/*");
    assert_eq!(result[1]["text"], "what is this?");
}

#[test]
fn test_snapshot_mime_type_snake_case() {
    let result = store(&json!([{
        "role": "user",
        "content": [
            {"type": "text", "text": "Caption", "mime_type": "text/plain"},
            {
                "type": "image",
                "source": {"type": "url", "url": "https://x.com/a.png", "mime_type": "image/png"},
            },
        ],
    }]));
    let content = &result[0]["content"];
    assert!(content.is_array());
    let text_part = &content[0];
    assert_eq!(text_part["mimeType"], "text/plain");
}

#[test]
fn test_snapshot_text_only_list_collapsed() {
    let result = store(&json!([{
        "role": "user",
        "content": [{"type": "text", "text": "Hello"}, {"type": "text", "text": " World"}],
    }]));
    assert_eq!(result[0]["content"], "Hello World");
}

#[test]
fn test_snapshot_legacy_binary_data_and_id() {
    let result = store(&json!([{
        "role": "user",
        "content": [
            {"type": "text", "text": "Caption"},
            {"type": "binary", "data": "base64data", "id": "file1", "mimeType": "image/png"},
        ],
    }]));
    let content = &result[0]["content"];
    assert!(content.is_array());
    let binary_part = &content[1];
    assert_eq!(binary_part["type"], "binary");
    assert_eq!(binary_part["data"], "base64data");
    assert_eq!(binary_part["id"], "file1");
}
