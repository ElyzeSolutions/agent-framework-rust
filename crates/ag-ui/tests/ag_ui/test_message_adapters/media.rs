use super::*;

#[test]
fn test_agui_system_role() {
    let messages = read(&json!([{"role": "system", "content": "System prompt"}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "system");
}

#[test]
fn test_agui_non_string_content() {
    let messages = read(&json!([{"role": "user", "content": {"nested": "object"}}]));
    assert_eq!(len(&messages), 1);
    assert_eq!(len(&messages[0]["contents"]), 1);
    assert_eq!(messages[0]["contents"][0]["type"], "text");
    assert!(has(&messages[0]["contents"][0]["text"], "nested"));
}

#[test]
fn test_agui_multimodal_legacy_binary_to_agent_framework() {
    let messages = read(&json!([{
        "role": "user",
        "content": [
            {"type": "text", "text": "See this image"},
            {"type": "binary", "mimeType": "image/png", "url": "https://example.com/image.png"},
        ],
    }]));
    assert_eq!(len(&messages), 1);
    assert_eq!(len(&messages[0]["contents"]), 2);
    assert_eq!(messages[0]["contents"][0]["type"], "text");
    assert_eq!(messages[0]["contents"][0]["text"], "See this image");
    assert_eq!(messages[0]["contents"][1]["type"], "uri");
    assert_eq!(
        messages[0]["contents"][1]["uri"],
        "https://example.com/image.png"
    );
    assert_eq!(messages[0]["contents"][1]["media_type"], "image/png");
}

#[test]
fn test_agui_multimodal_draft_source_base64_to_agent_framework() {
    let payload = BASE64.encode(b"abc");
    let messages = read(&json!([{
        "role": "user",
        "content": [{
            "type": "audio",
            "source": {"type": "base64", "data": payload, "mimeType": "audio/wav"},
        }],
    }]));
    assert_eq!(len(&messages), 1);
    assert_eq!(len(&messages[0]["contents"]), 1);
    assert_eq!(messages[0]["contents"][0]["type"], "data");
    assert_eq!(messages[0]["contents"][0]["media_type"], "audio/wav");
    assert!(messages[0]["contents"][0]["uri"].is_string());
    assert!(text(&messages[0]["contents"][0]["uri"]).starts_with("data:audio/wav;base64,"));
}

#[test]
fn test_agui_multimodal_invalid_base64_logs_warning() {
    let (messages, logs) = logs_of(|| {
        read(&json!([{
            "role": "user",
            "content": [{
                "type": "image",
                "source": {"type": "base64", "data": "abc", "mimeType": "image/png"},
            }],
        }]))
    });
    assert_eq!(len(&messages), 1);
    assert_eq!(len(&messages[0]["contents"]), 1);
    assert!(has(
        &json!(["data", "uri"]),
        &messages[0]["contents"][0]["type"]
    ));
    assert_eq!(
        messages[0]["contents"][0]["uri"],
        "data:image/png;base64,abc"
    );
    assert!(
        logs.iter()
            .any(|line| line.contains("Failed to decode AG-UI media payload as base64"))
    );
}

#[test]
fn test_agui_multimodal_mixed_order_preserved() {
    let messages = read(&json!([{
        "role": "user",
        "content": [
            {"type": "text", "text": "First"},
            {"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}},
            {"type": "text", "text": "Last"},
        ],
    }]));
    assert_eq!(len(&messages[0]["contents"]), 3);
    assert_eq!(messages[0]["contents"][0]["type"], "text");
    assert_eq!(messages[0]["contents"][0]["text"], "First");
    assert_eq!(messages[0]["contents"][1]["type"], "uri");
    assert_eq!(messages[0]["contents"][2]["type"], "text");
    assert_eq!(messages[0]["contents"][2]["text"], "Last");
}

#[test]
fn test_agui_message_without_id() {
    let messages = read(&json!([{"role": "user", "content": "No ID"}]));
    assert_eq!(len(&messages), 1);
    assert!(messages[0]["message_id"].is_null());
}

#[test]
fn test_agui_snapshot_format_preserves_multimodal_content() {
    let normalized = store(&json!([{
        "role": "user",
        "content": [
            {"type": "input_text", "text": "Caption"},
            {
                "type": "image",
                "source": {"type": "url", "url": "https://example.com/image.png", "mime_type": "image/png"},
            },
        ],
    }]));
    assert!(normalized[0]["content"].is_array());
    let content_parts = &normalized[0]["content"];
    assert_eq!(content_parts[0]["type"], "text");
    assert_eq!(content_parts[1]["type"], "binary");
    assert_eq!(content_parts[1]["mimeType"], "image/png");
    assert_eq!(content_parts[1]["url"], "https://example.com/image.png");
}

#[test]
fn test_agui_snapshot_format_reads_base64_value_field() {
    let payload = BASE64.encode(b"abc");
    let normalized = store(&json!([{
        "role": "user",
        "content": [{
            "type": "image",
            "source": {"type": "base64", "value": payload, "mimeType": "image/png"},
        }],
    }]));
    let binary_part = &normalized[0]["content"][0];
    assert_eq!(binary_part["type"], "binary");
    assert_eq!(binary_part["mimeType"], "image/png");
    assert_eq!(binary_part["data"], payload);
}

#[test]
fn test_snapshot_projection_preserves_legacy_media() {
    for (binary, media_type, source) in [
        (
            json!({"type": "binary", "mimeType": "image/png", "url": "https://example.com/image.png"}),
            json!("image"),
            json!({"type": "url", "value": "https://example.com/image.png", "mimeType": "image/png"}),
        ),
        (
            json!({"type": "binary", "mimeType": "audio/wav", "data": "YWJj"}),
            json!("audio"),
            json!({"type": "data", "value": "YWJj", "mimeType": "audio/wav"}),
        ),
        (
            json!({"type": "binary", "mimeType": "application/pdf", "id": "file-1"}),
            json!("document"),
            json!({"type": "file", "value": "file-1", "mimeType": "application/pdf"}),
        ),
    ] {
        let message = json!({"role": "user", "id": "m1", "content": [{"type": "text", "text": "hello"}, binary]});
        let projected = for_screen(&json!([message]));
        assert_eq!(projected[0]["content"][1]["type"], media_type);
        assert_eq!(projected[0]["content"][1]["source"], source);
        assert_eq!(store(&projected), json!([message]));
        assert_eq!(message["content"][1], binary);
    }
}

#[test]
fn test_snapshot_projection_converts_legacy_data_uri() {
    for (binary, media_type, source) in [
        (
            json!({"type": "binary", "data": "data:image/png;base64,YWJj"}),
            json!("image"),
            json!({"type": "data", "value": "YWJj", "mimeType": "image/png"}),
        ),
        (
            json!({"type": "binary", "mimeType": "image/png", "data": "data:image/png;base64,YWJj"}),
            json!("image"),
            json!({"type": "data", "value": "YWJj", "mimeType": "image/png"}),
        ),
        (
            json!({"type": "binary", "mimeType": "text/plain", "data": "data:text/plain,hello"}),
            json!("document"),
            json!({"type": "url", "value": "data:text/plain,hello", "mimeType": "text/plain"}),
        ),
    ] {
        let message = json!({"role": "user", "id": "m1", "content": [binary]});
        let projected = for_screen(&json!([message]));
        let part = &projected[0]["content"][0];
        assert_eq!(part["type"], media_type);
        assert_eq!(part["source"], source);
        let original = medium(&binary);
        let round_tripped = medium(part);
        assert!(!original.is_null());
        assert!(!round_tripped.is_null());
        assert_eq!(round_tripped["uri"], original["uri"]);
    }
}

#[test]
fn test_snapshot_media_round_trips_through_installed_protocol() {
    let message = json!({
        "role": "user",
        "id": "m1",
        "content": [{"type": "binary", "mimeType": "image/png", "url": "https://example.com/image.png"}],
        "extension": null,
    });
    let restored = through_event(&for_screen(&json!([message])));
    assert_eq!(len(&restored), 1);
    assert_eq!(restored, json!([message]));
}

#[test]
fn test_snapshot_projection_preserves_media_kind() {
    for (source_type, value) in [
        (json!("url"), json!("https://example.com/content")),
        (json!("data"), json!("AQID")),
    ] {
        for (media_type, mime_type, expected_mime) in [
            (json!("image"), json!(null), json!("image/*")),
            (
                json!("image"),
                json!("application/octet-stream"),
                json!("application/octet-stream"),
            ),
            (json!("document"), json!("image/png"), json!("image/png")),
        ] {
            let mut source = json!({"type": source_type, "value": value});
            if is_filled(&mime_type) {
                source["mimeType"] = mime_type.clone();
            }
            let message = json!({"role": "user", "id": "m1", "content": [{"type": media_type, "source": source}]});
            let stored = store(&json!([message]));
            let projected = for_screen(&stored);
            let part = &projected[0]["content"][0];
            assert_eq!(part["type"], media_type);
            assert_eq!(part["source"]["mimeType"], expected_mime);
            assert_eq!(store(&projected), stored);
            assert_eq!(through_event(&projected), stored);
        }
    }
}

#[test]
fn test_agui_snapshot_format_base64_value_preferred_over_data() {
    let value_payload = BASE64.encode(b"new-spec");
    let data_payload = BASE64.encode(b"legacy");
    let normalized = store(&json!([{
        "role": "user",
        "content": [{
            "type": "image",
            "source": {
                "type": "base64",
                "value": value_payload,
                "data": data_payload,
                "mimeType": "image/png",
            },
        }],
    }]));
    let binary_part = &normalized[0]["content"][0];
    assert_eq!(binary_part["data"], value_payload);
}

#[test]
fn test_agui_snapshot_format_base64_data_field_backward_compat() {
    let payload = BASE64.encode(b"legacy");
    let normalized = store(&json!([{
        "role": "user",
        "content": [{
            "type": "image",
            "source": {"type": "base64", "data": payload, "mimeType": "image/png"},
        }],
    }]));
    let binary_part = &normalized[0]["content"][0];
    assert_eq!(binary_part["data"], payload);
}
