//! Limits of the contents that no test of Python covers.

use agent_framework_types::{
    AgentResponseUpdate, Content, ContentKind, DataUri, ErrorKind, MediaContent, Message,
    ToolOutput, detect_media_type, detect_media_type_of_base64, without_additional_properties,
};
use serde_json::{Value, from_value, json};

fn read(json: Value) -> Result<Content, String> {
    from_value(json).map_err(|error: serde_json::Error| error.to_string())
}

fn with_uri(uri: &str) -> Content {
    Content::new(ContentKind::Data(MediaContent {
        uri: uri.into(),
        ..MediaContent::default()
    }))
}

#[test]
fn only_a_function_call_can_be_hosted() {
    let error = read(json!({"type": "text", "text": "x", "hosted": true})).unwrap_err();
    assert!(error.contains("only a function_call"), "{error}");
    let content = read(json!({"type": "text", "text": "x", "hosted": null})).unwrap();
    assert_eq!(content, Content::text("x"));
}

#[test]
fn a_server_label_must_be_a_text() {
    for (label, is_valid) in [(json!(1), false), (json!("a"), true), (json!(null), true)] {
        let content = json!({"type": "text", "additional_properties": {"server_label": label}});
        assert_eq!(read(content).is_ok(), is_valid, "{label}");
    }
}

#[test]
fn bytes_in_a_field_of_their_own_are_refused() {
    let error = read(json!({"type": "data", "data": "AAAA", "media_type": "image/png"}));
    assert!(error.unwrap_err().contains("'uri'"));
}

#[test]
fn images_in_a_list_are_contents() {
    let content = read(json!({"type": "image_generation_tool_result", "outputs":
        [{"type": "hosted_file", "file_id": "f"}, {"url": "https://example.com/a.png"}]}));
    let content = content.unwrap();
    let ContentKind::ImageGenerationResult(result) = &content.kind else {
        panic!("{content:?}")
    };
    let expected = ToolOutput::List(vec![
        Content::hosted_file("f").into(),
        json!({"url": "https://example.com/a.png"}).into(),
    ]);
    assert_eq!(result.outputs, Some(expected));
}

#[test]
fn a_text_stands_for_a_text_part_everywhere() {
    let update: AgentResponseUpdate = from_value(json!({"contents": ["a", null, "b"]})).unwrap();
    assert_eq!(update.text(), "ab");
    let result = json!({"type": "function_result", "call_id": "c", "items": ["a"]});
    let items = read(result).unwrap();
    let items = items.as_function_result().unwrap().items.as_deref();
    assert_eq!(items, Some([Content::text("a")].as_slice()));

    let error = Content::list_from_json(json!(["a", 1])).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidType);
}

#[test]
fn a_message_has_one_name_for_its_type() {
    let error = from_value::<Message>(json!({"type": "chat_message", "role": "user"}));
    assert!(error.unwrap_err().to_string().contains("Type mismatch"));
    let message: Message = from_value(json!({"role": "user", "contents": null})).unwrap();
    assert_eq!(message.contents, []);
}

#[test]
fn an_empty_list_is_a_result_without_parts() {
    for output in [ToolOutput::from(json!([])), Vec::<Content>::new().into()] {
        let content = Content::function_result("c", output);
        let result = content.as_function_result().unwrap();
        assert_eq!(result.items.as_deref(), Some([].as_slice()));
        assert_eq!(result.text(), "");
    }
}

#[test]
fn base64_with_line_breaks_or_loose_bits_is_readable() {
    let content = with_uri("data:text/plain;base64,aGVs\r\nbG8=\n");
    assert_eq!(content.bytes().unwrap(), Some(b"hello".to_vec()));
    // `aGVsbG9=` has two unused bits that are not zero.
    let content = with_uri("data:text/plain;base64,aGVsbG9=");
    assert_eq!(content.bytes().unwrap(), Some(b"hello".to_vec()));
    assert!(detect_media_type_of_base64("iVBO\nRw0KGgo=").is_err());
}

#[test]
fn a_data_address_keeps_its_parts() {
    let parts = DataUri::parse("data:text/csv;charset=utf-8;,a,b;base64,c").unwrap();
    assert_eq!(parts.media_type, "text/csv");
    assert!(!parts.is_base64);
    assert_eq!(parts.payload, "a,b;base64,c");
    for uri in ["https://example.com/a,b", "data:text/plain", "DATA:,x"] {
        assert_eq!(DataUri::parse(uri).unwrap_err().kind(), ErrorKind::Content);
    }
    for uri in ["", "no scheme"] {
        assert_eq!(
            Content::uri(uri, None).unwrap_err().kind(),
            ErrorKind::Content
        );
    }
}

#[test]
fn marks_count_only_at_their_place() {
    let far = [b"<?xml?>".as_slice(), &[b' '; 510], b"<svg/>"].concat();
    assert_eq!(detect_media_type(&far), None);
    assert_eq!(detect_media_type(b"\x0b<svg\x0b/>"), Some("image/svg+xml"));
    for data in [b"".as_slice(), b"RIFF", b"BM", b"\xff", b"<svg", b"   "] {
        assert_eq!(detect_media_type(data), None, "{data:?}");
    }
}

/// A model must not see the data of the program. A file must keep it, also after a panic in the middle.
#[test]
fn the_data_of_the_program_is_hidden_only_while_a_value_is_written_for_a_model() {
    let inner = Content::text("a").with_property("tenant", "secret");
    let content = Content::function_result("1", vec![inner]).with_property("user", "secret");
    let has_secret = || {
        content.to_json()["additional_properties"]["user"] == "secret"
            && serde_json::to_string(&content).unwrap().contains("secret")
    };
    let hidden = without_additional_properties(|| {
        // One write inside of another one.
        without_additional_properties(|| ());
        serde_json::to_string(&content).unwrap()
    });
    assert!(!hidden.contains("secret"), "{hidden}");
    assert!(has_secret());
    let write = || without_additional_properties(|| panic!("in the middle"));
    assert!(std::panic::catch_unwind(write).is_err());
    assert!(has_secret());
}
