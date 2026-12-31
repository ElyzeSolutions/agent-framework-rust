use super::*;

mod test_reasoning_round_trip {
    use super::*;

    #[test]
    fn test_reasoning_skipped_on_inbound() {
        let messages_input = json!([
            {"id": "u1", "role": "user", "content": "Hello"},
            {"id": "r1", "role": "reasoning", "content": "Thinking..."},
            {"id": "a1", "role": "assistant", "content": "Hi there"},
        ]);
        let result = read(&messages_input);
        let roles = items(&result).map(|m| m["role"].clone()).collect::<Value>();
        assert!(!has(&roles, "reasoning"));
        assert_eq!(len(&result), 2);
    }

    #[test]
    fn test_reasoning_preserved_in_snapshot_format() {
        let messages_input = json!([
            {"id": "u1", "role": "user", "content": "Hello"},
            {"id": "r1", "role": "reasoning", "content": "Thinking about this..."},
            {"id": "a1", "role": "assistant", "content": "Answer"},
        ]);
        let result = store(&messages_input);
        let reasoning_msgs = items(&result)
            .filter(|m| m["role"] == "reasoning")
            .cloned()
            .collect::<Value>();
        assert_eq!(len(&reasoning_msgs), 1);
        assert_eq!(reasoning_msgs[0]["content"], "Thinking about this...");
    }

    #[test]
    fn test_reasoning_with_encrypted_value_in_snapshot_format() {
        let messages_input = json!([{
            "id": "r1",
            "role": "reasoning",
            "content": "visible",
            "encryptedValue": "secret-data",
        }]);
        let result = store(&messages_input);
        assert_eq!(len(&result), 1);
        assert_eq!(result[0]["role"], "reasoning");
        assert_eq!(result[0]["encryptedValue"], "secret-data");
    }

    #[test]
    fn test_reasoning_encrypted_value_snake_case_normalized() {
        let messages_input = json!([{
            "id": "r1",
            "role": "reasoning",
            "content": "visible",
            "encrypted_value": "snake-case-data",
        }]);
        let result = store(&messages_input);
        assert_eq!(len(&result), 1);
        assert_eq!(result[0]["encryptedValue"], "snake-case-data");
        assert!(!has(&result[0], "encrypted_value"));
    }

    #[test]
    fn test_multi_turn_with_reasoning_in_prior_snapshot() {
        let messages_input = json!([
            {"id": "u1", "role": "user", "content": "First question"},
            {"id": "r1", "role": "reasoning", "content": "Prior reasoning"},
            {"id": "a1", "role": "assistant", "content": "First answer"},
            {"id": "u2", "role": "user", "content": "Follow-up question"},
        ]);
        let result = read(&messages_input);
        let roles = items(&result).map(|m| m["role"].clone()).collect::<Value>();
        assert_eq!(roles, json!(["user", "assistant", "user"]));
        let mut texts = json!([]);
        for m in items(&result) {
            for c in items(&m["contents"]) {
                if has(c, "text") && is_filled(&c["text"]) {
                    push(&mut texts, c["text"].clone());
                }
            }
        }
        assert!(has(&texts, "First question"));
        assert!(has(&texts, "First answer"));
        assert!(has(&texts, "Follow-up question"));
        assert!(!has(&texts, "Prior reasoning"));
    }
}

#[test]
fn test_parse_multimodal_media_part_base64_value_field() {
    let result = medium(&json!({
        "type": "image",
        "source": {"type": "base64", "value": "aGVsbG8=", "mimeType": "image/png"},
    }));
    assert!(!result.is_null());
    assert!(has(&result["uri"], "aGVsbG8="));
}

#[test]
fn test_parse_multimodal_media_part_data_source_value_field() {
    let result = medium(&json!({
        "type": "image",
        "source": {"type": "data", "value": "aGVsbG8=", "mimeType": "image/png"},
    }));
    assert!(!result.is_null());
    assert!(has(&result["uri"], "aGVsbG8="));
}

#[test]
fn test_parse_multimodal_media_part_base64_data_field_backward_compat() {
    let result = medium(&json!({
        "type": "image",
        "source": {"type": "base64", "data": "aGVsbG8=", "mimeType": "image/png"},
    }));
    assert!(!result.is_null());
    assert!(has(&result["uri"], "aGVsbG8="));
}

#[test]
fn test_parse_multimodal_media_part_value_preferred_over_data() {
    let result = medium(&json!({
        "type": "image",
        "source": {"type": "base64", "value": "dmFsdWU=", "data": "ZGF0YQ==", "mimeType": "image/png"},
    }));
    assert!(!result.is_null());
    assert!(has(&result["uri"], "dmFsdWU="));
}

#[test]
fn test_parse_multimodal_media_part_unknown_source_value_fallback() {
    let result = medium(&json!({
        "type": "image",
        "source": {"type": "custom", "value": "aGVsbG8=", "mimeType": "image/png"},
    }));
    assert!(!result.is_null());
    assert!(has(&result["uri"], "aGVsbG8="));
}

#[test]
fn test_parse_multimodal_media_part_url_value_field() {
    let result = medium(&json!({
        "type": "document",
        "source": {
            "type": "url",
            "value": "https://example.com/files/document.pdf",
            "mime_type": "application/pdf",
        },
    }));
    assert!(!result.is_null());
    assert_eq!(result["uri"], "https://example.com/files/document.pdf");
    assert_eq!(result["media_type"], "application/pdf");
}

#[test]
fn test_parse_multimodal_media_part_url_field_backward_compat() {
    let from_url = medium(
        &json!({"type": "image", "source": {"type": "url", "url": "https://example.com/a.png"}}),
    );
    assert!(!from_url.is_null());
    assert_eq!(from_url["uri"], "https://example.com/a.png");
    let from_uri = medium(
        &json!({"type": "image", "source": {"type": "uri", "uri": "https://example.com/b.png"}}),
    );
    assert!(!from_uri.is_null());
    assert_eq!(from_uri["uri"], "https://example.com/b.png");
}
