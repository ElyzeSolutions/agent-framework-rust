//! Limits of the contents that no test of Python covers.

use agent_framework_types::{
    AgentResponseUpdate, ApprovalRequest, Content, ContentKind, DataUri, ErrorKind, FunctionCall,
    McpCall, MediaContent, Message, ToolOutput, detect_media_type, detect_media_type_of_base64,
    without_additional_properties,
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

/// Properties are open, so a program or a join can bring a label that no reader accepts.
#[test]
fn a_label_that_no_reader_accepts_is_not_written() {
    let call = |name: Option<&str>, label: Value| {
        let call = FunctionCall {
            server_name: name.map(str::to_owned),
            ..FunctionCall::new("c", "n", "{}")
        };
        Content::from(call)
            .with_property("server_label", label)
            .with_property("other", 1)
    };
    for (content, is_written) in [
        (call(Some("one"), json!("two")), false),
        (call(Some("one"), json!("")), false),
        (call(Some("one"), json!("one")), true),
        (call(Some("one"), json!(null)), true),
        (call(None, json!("two")), true),
        (call(None, json!(5)), false),
        (Content::text("x").with_property("server_label", 5), false),
    ] {
        let json = content.to_json();
        let has_label = json["additional_properties"].get("server_label").is_some();
        assert_eq!(has_label, is_written, "{json:?}");
        let restored = Content::from_json(json).unwrap();
        if let (Some(old), Some(new)) = (content.as_function_call(), restored.as_function_call()) {
            assert_eq!(new.hosted, old.hosted);
            assert!(old.server_name.is_none() || new.server_name == old.server_name);
            assert_eq!(restored.additional_properties["other"], 1);
        }
        let request = Content::approval_request("i", content).to_json();
        Content::from_json(request).unwrap();
    }
}

#[test]
fn a_request_without_a_call_does_not_spoil_its_message() {
    let no_calls = [
        json!("f"),
        json!([]),
        json!({}),
        json!({"type": ""}),
        json!({"name": "f"}),
    ];
    for call in [None].into_iter().chain(no_calls.map(Some)) {
        let mut request = json!({"type": "function_approval_request", "id": "r", "user_input_request": true,
            "additional_properties": {}});
        if let Some(call) = call {
            request["function_call"] = call;
        }
        let saved = json!({"type": "message", "role": "assistant", "additional_properties": {},
            "contents": [{"type": "text", "text": "x", "additional_properties": {}}, request]});
        let message: Message = from_value(saved.clone()).unwrap();
        assert_eq!(message.text(), "x");
        let request = &message.contents[1];
        assert!(matches!(request.kind, ContentKind::Other(_)));
        assert!(request.to_approval_response(true).is_err());
        assert_eq!(serde_json::to_value(&message).unwrap(), saved);
    }
}

/// A decision about something that is no call approves nothing. Without any call, the id says which request it means.
#[test]
fn a_decision_about_no_call_does_not_spoil_its_message() {
    for call in [json!("f"), json!([]), json!({}), json!({"name": "f"})] {
        let saved = json!({"type": "function_approval_response", "id": "r", "approved": true, "function_call": call,
            "additional_properties": {}});
        let content = read(saved.clone()).unwrap();
        assert_eq!(content.as_approval_response(), None);
        assert_eq!(Value::from(content.to_json()), saved);
    }
    let content = read(
        json!({"type": "function_approval_response", "id": "r", "approved": true,
        "function_call": null}),
    );
    let content = content.unwrap();
    let response = content.as_approval_response().unwrap();
    assert!(response.approved && response.function_call.is_none());
}

#[test]
fn a_safety_check_keeps_all_its_fields() {
    let saved = json!({"type": "computer_tool_call", "call_id": "c", "id": "i", "actions": [{"type": "wait"}],
        "user_input_request": true, "additional_properties": {},
        "pending_safety_checks": [{"id": "a"}, {"id": "b", "code": "x", "url": "https://example.com", "n": null}]});
    let content = read(saved.clone()).unwrap();
    assert_eq!(Value::from(content.to_json()), saved);
    let checks = &content.as_computer_call().unwrap().pending_safety_checks;
    let other = &checks.as_ref().unwrap()[1].other;
    assert_eq!(other["url"], "https://example.com");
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

#[test]
fn a_consent_keeps_the_id_of_the_service() {
    let json = json!({
        "type": "oauth_consent_request",
        "id": "oa1",
        "consent_link": "https://c.example/x",
        "user_input_request": true,
        "additional_properties": {},
    });
    let content: Content = from_value(json.clone()).unwrap();
    let ContentKind::ConsentRequest(request) = &content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(request.id.as_deref(), Some("oa1"));
    assert_eq!(serde_json::to_value(&content).unwrap(), json);
}

#[test]
fn a_field_that_a_type_does_not_have_can_be_read() {
    let question = json!({"type": "text", "text": "Your name?", "id": "question-1"});
    let content = read(question).unwrap();
    assert_eq!(content.unknown_field("id"), Some(&"question-1".into()));
    assert_eq!(content.unknown_field("text"), None);
}

/// The person who decides sees the tool and its arguments, for a local call and for one of a server.
#[test]
fn a_question_for_approval_names_the_tool_and_its_arguments() {
    let local = Content::function_call("c", "send_mail", r#"{"to": "Ada"}"#);
    let on_server = Content::from(McpCall {
        tool_name: "delete".to_owned(),
        server_name: Some("files".to_owned()),
        ..McpCall::default()
    });
    for (call, tool, server, arguments) in [
        (local, "send_mail", None, json!({"to": "Ada"})),
        (on_server, "delete", Some("files"), json!({})),
        (Content::text("no call"), "", None, json!({})),
    ] {
        let content = Content::approval_request("a", call);
        let request: &ApprovalRequest = content.as_approval_request().unwrap();
        assert_eq!(request.tool_name(), tool);
        assert_eq!(request.server_name(), server);
        assert_eq!(Value::from(request.arguments()), arguments);
    }
}
