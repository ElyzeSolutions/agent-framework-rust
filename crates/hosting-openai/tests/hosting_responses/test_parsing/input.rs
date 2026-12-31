//! The input of a request.

use agent_framework_core::types::{ContentKind, Message};
use agent_framework_hosting_openai::responses::messages_from_responses_input;
use serde_json::{Value, json};

fn read(input: &Value) -> Vec<Message> {
    messages_from_responses_input(input).unwrap()
}

fn mistake(input: &Value) -> String {
    let error = messages_from_responses_input(input).unwrap_err();
    assert_eq!(error.status.as_u16(), 400);
    error.message.into_owned()
}

mod test_messages_from_responses_input {
    use super::*;

    #[test]
    fn test_string_input_becomes_single_user_message() {
        let messages = read(&json!("hello"));
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].text(), "hello");
    }

    #[test]
    fn test_input_text_items_collapse_into_one_user_message() {
        let messages = read(&json!([
            {"type": "input_text", "text": "a"}, {"type": "input_text", "text": "b"},
        ]));
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].text(), "a b");
    }

    #[test]
    fn test_text_items_require_non_empty_string_text() {
        for text in [json!(null), json!(""), json!(42)] {
            let text = mistake(&json!([{"type": "input_text", "text": text}]));
            assert!(text.contains("non-empty string `text`"), "{text}");
        }
    }

    #[test]
    fn test_message_envelope_with_string_content() {
        let messages = read(&json!([
            {"type": "message", "role": "system", "content": "be brief"},
            {"type": "message", "role": "user", "content": "hi"},
        ]));
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, "system");
        assert_eq!(messages[1].role, "user");
        assert_eq!(messages[0].text(), "be brief");
    }

    #[test]
    fn test_message_envelope_without_type() {
        let messages = read(&json!([
            {"role": "developer", "content": "be brief"},
            {"role": "user", "content": [{"type": "input_text", "text": "hi"}]},
        ]));
        let messages: Vec<_> = messages
            .iter()
            .map(|one| (one.role.as_str(), one.text()))
            .collect();
        let expected = [
            ("developer", "be brief".to_owned()),
            ("user", "hi".to_owned()),
        ];
        assert_eq!(messages, expected);
    }

    #[test]
    fn test_message_envelope_with_content_parts() {
        let messages = read(&json!([
            {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "describe this"}]},
        ]));
        assert_eq!(messages[0].text(), "describe this");
    }

    #[test]
    fn test_message_envelope_marks_refusal_text() {
        let messages = read(&json!([{
            "type": "message",
            "role": "assistant",
            "content": [{"type": "refusal", "refusal": "I cannot help."}],
        }]));
        let content = &messages[0].contents[0];
        assert_eq!(content.as_text(), Some("I cannot help."));
        assert!(content.is_refusal());
        assert_eq!(
            Value::Object(content.additional_properties.clone()),
            json!({"core": {"model_output_kind": "refusal"}, "model_output_kind": "refusal"})
        );
    }

    #[test]
    fn test_message_envelope_rejects_non_object_content_item() {
        let text = mistake(&json!([{"type": "message", "role": "user", "content": ["bad"]}]));
        assert!(
            text.contains("content") && text.contains("object"),
            "{text}"
        );
    }

    #[test]
    fn test_message_envelope_rejects_invalid_content_shape() {
        let text = mistake(&json!([{"type": "message", "role": "user", "content": 42}]));
        assert!(
            text.contains("`content` must be a string or list"),
            "{text}"
        );
    }

    #[test]
    fn test_message_envelope_requires_supported_role() {
        for role in [json!(null), json!(""), json!("moderator"), json!(42)] {
            let text = mistake(&json!([{"type": "message", "role": role, "content": "hello"}]));
            assert!(text.contains("message `role`"), "{text}");
        }
    }

    #[test]
    fn test_message_envelope_requires_non_empty_content() {
        for item in [
            json!({"type": "message", "role": "user"}),
            json!({"type": "message", "role": "user", "content": ""}),
            json!({"type": "message", "role": "user", "content": []}),
        ] {
            let text = mistake(&json!([item]));
            assert!(text.contains("content"), "{text}");
        }
    }

    #[test]
    fn test_input_file_via_url() {
        let messages = read(&json!([
            {"type": "input_file", "file_url": "https://example.com/report.pdf", "mime_type": "application/pdf"},
        ]));
        let media = messages[0].contents[0].as_media().unwrap();
        assert_eq!(media.uri, "https://example.com/report.pdf");
        assert_eq!(media.media_type.as_deref(), Some("application/pdf"));
    }

    #[test]
    fn test_input_file_via_file_id() {
        let messages = read(&json!([
            {"type": "input_file", "file_id": "file_123", "filename": "report.pdf"},
        ]));
        let content = &messages[0].contents[0];
        let ContentKind::HostedFile(file) = &content.kind else {
            panic!("{content:?}");
        };
        assert_eq!(file.file_id, "file_123");
        assert_eq!(file.name.as_deref(), Some("report.pdf"));
        let properties = &content.additional_properties;
        assert_eq!(properties["openai"]["content_type"], "input_file");
        assert_eq!(properties["openai_content_type"], "input_file");
    }

    #[test]
    fn test_input_file_via_file_data() {
        for data in ["data:application/pdf;base64,JVBERi0xLjQK", "JVBERi0xLjQK"] {
            let messages = read(&json!([
                {"type": "input_file", "file_data": data, "filename": "report.pdf"},
            ]));
            let content = &messages[0].contents[0];
            assert_eq!(content.kind.type_name(), "data");
            assert_eq!(content.media_type(), Some("application/pdf"));
            let media = content.as_media().unwrap();
            assert_eq!(media.uri, "data:application/pdf;base64,JVBERi0xLjQK");
            assert_eq!(media.name.as_deref(), Some("report.pdf"));
            assert_eq!(
                content.additional_properties["openai_content_type"],
                "input_file"
            );
        }
    }

    #[test]
    fn test_input_file_plain_base64_without_known_type_is_octet_stream() {
        for item in [
            json!({"type": "input_file", "file_data": "JVBERi0xLjQK"}),
            json!({"type": "input_file", "file_data": "JVBERi0xLjQK", "filename": "data.unknownext"}),
        ] {
            let messages = read(&json!([item]));
            let kind = messages[0].contents[0].media_type();
            assert_eq!(kind, Some("application/octet-stream"));
        }
    }

    #[test]
    fn test_input_file_with_invalid_file_data_raises() {
        for data in [
            json!(""),
            json!(123),
            json!("data:application/pdf;base64"),
            json!("data:text/plain,hello%20world"),
            json!("data:application/pdf;base64,!!!!"),
            json!("!!!!"),
            json!("A"),
        ] {
            let text = mistake(&json!([{"type": "input_file", "file_data": data}]));
            assert!(text.contains("file_data"), "{text}");
        }
    }

    #[test]
    fn test_input_file_missing_anchor_raises() {
        let text = mistake(&json!([{"type": "input_file"}]));
        assert!(text.contains("input_file"), "{text}");
    }

    #[test]
    fn test_pending_text_flushes_before_message_envelope() {
        let messages = read(&json!([
            {"type": "input_text", "text": "first"},
            {"type": "message", "role": "user", "content": "second"},
        ]));
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text(), "first");
        assert_eq!(messages[1].text(), "second");
    }

    #[test]
    fn test_image_url_via_string() {
        let messages = read(&json!([
            {"type": "input_image", "image_url": "https://example.com/cat.png", "detail": "high"},
        ]));
        assert_eq!(messages.len(), 1);
        let content = &messages[0].contents[0];
        assert_eq!(
            content.as_media().unwrap().uri,
            "https://example.com/cat.png"
        );
        let properties = &content.additional_properties;
        let expected = json!({"content_type": "input_image", "image_detail": "high"});
        assert_eq!(properties["openai"], expected);
        assert_eq!(properties["openai_content_type"], "input_image");
        assert_eq!(properties["detail"], "high");
    }

    #[test]
    fn test_image_url_via_object() {
        let messages = read(&json!([
            {"type": "input_image", "image_url": {"url": "https://example.com/cat.png"}},
        ]));
        let media = messages[0].contents[0].as_media().unwrap();
        assert_eq!(media.uri, "https://example.com/cat.png");
    }

    #[test]
    fn test_image_data_url_keeps_its_media_type() {
        let url = "data:image/png;base64,iVBORw0KGgo=";
        for image in [json!({"url": url}), json!(url)] {
            let messages = read(&json!([{"type": "input_image", "image_url": image}]));
            let content = &messages[0].contents[0];
            assert_eq!(content.kind.type_name(), "data");
            assert_eq!(content.as_media().unwrap().uri, url);
            assert_eq!(content.media_type(), Some("image/png"));
        }
    }

    #[test]
    fn test_image_https_url_keeps_generic_image_media_type() {
        let messages = read(&json!([
            {"type": "input_image", "image_url": "https://example.com/cat.png"},
        ]));
        let media = messages[0].contents[0].as_media().unwrap();
        assert_eq!(media.media_type.as_deref(), Some("image/*"));
    }

    #[test]
    fn test_unknown_input_type_raises() {
        let text = mistake(&json!([{"type": "weird"}]));
        assert!(text.contains("Unsupported"), "{text}");
    }

    #[test]
    fn test_empty_list_raises() {
        assert!(mistake(&json!([])).contains("non-empty"));
    }

    #[test]
    fn test_empty_string_raises() {
        assert!(mistake(&json!("")).contains("non-empty"));
    }

    #[test]
    fn test_non_string_non_list_raises() {
        assert!(mistake(&json!(42)).contains("`input`"));
    }

    #[test]
    fn test_image_url_missing_raises() {
        let text = mistake(&json!([{"type": "input_image"}]));
        assert!(text.contains("image_url"), "{text}");
    }
}
