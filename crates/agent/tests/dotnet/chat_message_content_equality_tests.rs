//! `ChatMessageContentEqualityTests`: when a store has a message already, so that it saves it only one time.

use agent_framework_agent::new_messages;
use agent_framework_core::types::{Message, Role};
use serde_json::{Value, json};

fn message(role: Role, contents: Value) -> Message {
    Message::new(role, serde_json::from_value(contents).unwrap())
}

fn text(role: Role, text: &str) -> Message {
    message(role, json!([{"type": "text", "text": text}]))
}

fn with_id(mut message: Message, id: &str) -> Message {
    message.message_id = Some(id.into());
    message
}

/// True when a store with the first message does not save the second one.
fn is_stored(stored: &Message, incoming: &Message) -> bool {
    // A single message of a person is no proof. The two of them have a common start.
    let start = with_id(text(Role::USER, "start"), "start");
    let incoming = [start.clone(), incoming.clone()];
    new_messages(&[start, stored.clone()], &incoming).is_empty()
}

/// Compares in both directions.
fn are_same(a: &Message, b: &Message) -> bool {
    let is_same = is_stored(a, b);
    assert_eq!(is_stored(b, a), is_same);
    is_same
}

/// Compares two answers with these contents.
fn have_same(a: Value, b: Value) -> bool {
    are_same(&message(Role::ASSISTANT, a), &message(Role::ASSISTANT, b))
}

/// Compares two answers with one content of this kind, that has these fields.
fn is_same_content(kind: &str, a: &Value, b: &Value) -> bool {
    let content = |fields: &Value| {
        let mut content = fields.clone();
        content["type"] = kind.into();
        json!([content])
    };
    have_same(content(a), content(b))
}

fn data(bytes: &str, media_type: &str, name: Option<&str>) -> Value {
    let mut content =
        json!({"uri": format!("data:{media_type};base64,{bytes}"), "media_type": media_type});
    if let Some(name) = name {
        content["additional_properties"] = json!({"filename": name});
    }
    content
}

fn call(arguments: &Value) -> Value {
    json!({"call_id": "call-1", "name": "fn", "arguments": arguments})
}

#[test]
fn different_message_id_returns_false() {
    let hello = text(Role::USER, "Hello");
    assert!(!are_same(
        &with_id(hello.clone(), "msg-1"),
        &with_id(hello, "msg-2")
    ));
}

#[test]
fn matching_message_id_sufficient_despite_different_content() {
    let hello = with_id(text(Role::USER, "Hello"), "msg-1");
    let goodbye = with_id(text(Role::ASSISTANT, "Goodbye"), "msg-1");
    assert!(are_same(&hello, &goodbye));
}

#[test]
fn different_role_returns_false() {
    let (question, answer) = (text(Role::USER, "Hello"), text(Role::ASSISTANT, "Hello"));
    assert!(!are_same(&question, &answer));
}

#[test]
fn text_content_is_case_sensitive() {
    assert!(!are_same(
        &text(Role::USER, "Hello"),
        &text(Role::USER, "hello")
    ));
}

mod reasoning {
    use super::*;

    fn is_same(a: &Value, b: &Value) -> bool {
        is_same_content("text_reasoning", a, b)
    }

    #[test]
    fn equal_text_reasoning_content_returns_true() {
        let thought = json!({"text": "thinking...", "protected_data": "opaque"});
        assert!(is_same(&thought, &thought));
    }

    #[test]
    fn different_reasoning_text_returns_false() {
        assert!(!is_same(
            &json!({"text": "alpha"}),
            &json!({"text": "beta"})
        ));
    }

    #[test]
    fn different_protected_data_returns_false() {
        let thought = |data: &str| json!({"text": "same", "protected_data": data});
        assert!(!is_same(&thought("x"), &thought("y")));
    }
}

mod files {
    use super::*;

    #[test]
    fn equal_data_content_returns_true() {
        let file = data("cGF5bG9hZA==", "application/octet-stream", Some("file.bin"));
        assert!(is_same_content("data", &file, &file));
    }

    #[test]
    fn different_data_bytes_returns_false() {
        let file = |bytes| data(bytes, "text/plain", None);
        assert!(!is_same_content("data", &file("YWFh"), &file("YmJi")));
    }

    #[test]
    fn different_media_type_returns_false() {
        let file = |media_type| data("AQID", media_type, None);
        let (png, jpeg) = (file("image/png"), file("image/jpeg"));
        assert!(!is_same_content("data", &png, &jpeg));
    }

    #[test]
    fn different_data_content_name_returns_false() {
        let file = |name| data("AQID", "image/png", Some(name));
        assert!(!is_same_content("data", &file("a.png"), &file("b.png")));
    }

    #[test]
    fn equal_uri_content_returns_true() {
        let link = json!({"uri": "https://example.com/image.png", "media_type": "image/png"});
        assert!(is_same_content("uri", &link, &link));
    }

    #[test]
    fn different_uri_returns_false() {
        let link = |uri| json!({"uri": uri, "media_type": "image/png"});
        let (a, b) = (
            link("https://a.example.com/x"),
            link("https://b.example.com/x"),
        );
        assert!(!is_same_content("uri", &a, &b));
    }

    #[test]
    fn different_uri_media_type_returns_false() {
        let link =
            |media_type| json!({"uri": "https://example.com/file", "media_type": media_type});
        assert!(!is_same_content(
            "uri",
            &link("image/png"),
            &link("image/jpeg")
        ));
    }

    fn hosted(file_id: &str, media_type: &str, name: &str) -> Value {
        json!({"file_id": file_id, "media_type": media_type, "name": name})
    }

    #[test]
    fn equal_hosted_file_content_returns_true() {
        let file = hosted("file-abc", "text/csv", "data.csv");
        assert!(is_same_content("hosted_file", &file, &file));
    }

    /// Compares a file with one that differs in one field.
    fn differs_from(other: &Value) -> bool {
        !is_same_content(
            "hosted_file",
            &hosted("file-abc", "text/csv", "data.csv"),
            other,
        )
    }

    #[test]
    fn different_file_id_returns_false() {
        assert!(differs_from(&hosted("file-xyz", "text/csv", "data.csv")));
    }

    #[test]
    fn different_hosted_file_media_type_returns_false() {
        assert!(differs_from(&hosted("file-abc", "text/plain", "data.csv")));
    }

    #[test]
    fn different_hosted_file_name_returns_false() {
        assert!(differs_from(&hosted("file-abc", "text/csv", "other.csv")));
    }
}

mod errors {
    use super::*;

    fn is_same(a: &Value, b: &Value) -> bool {
        is_same_content("error", a, b)
    }

    #[test]
    fn equal_error_content_returns_true() {
        let error = json!({"message": "fail", "error_code": "E001"});
        assert!(is_same(&error, &error));
    }

    #[test]
    fn different_error_message_returns_false() {
        assert!(!is_same(
            &json!({"message": "fail"}),
            &json!({"message": "crash"})
        ));
    }

    #[test]
    fn different_error_code_returns_false() {
        let error = |code: &str| json!({"message": "fail", "error_code": code});
        assert!(!is_same(&error("E001"), &error("E002")));
    }

    #[test]
    fn different_error_details_returns_false() {
        let error = |details: &str| json!({"message": "unavailable", "error_details": details});
        assert!(!is_same(&error("Inventory"), &error("Shipping")));
    }
}

mod calls {
    use super::*;

    fn is_same(a: &Value, b: &Value) -> bool {
        is_same_content("function_call", a, b)
    }

    #[test]
    fn equal_function_call_content_returns_true() {
        assert!(is_same(
            &call(&json!({"city": "Seattle", "days": 2})),
            &call(&json!({"days": 2, "city": "Seattle"}))
        ));
    }

    #[test]
    fn different_call_id_returns_false() {
        let weather = |id: &str| json!({"call_id": id, "name": "get_weather", "arguments": {}});
        assert!(!is_same(&weather("call-1"), &weather("call-2")));
    }

    #[test]
    fn different_function_name_returns_false() {
        let call = |name: &str| json!({"call_id": "call-1", "name": name, "arguments": {}});
        assert!(!is_same(&call("get_weather"), &call("get_time")));
    }

    #[test]
    fn different_arguments_returns_false() {
        assert!(!is_same(
            &call(&json!({"x": "1"})),
            &call(&json!({"x": "2"}))
        ));
    }

    #[test]
    fn different_argument_names_return_false() {
        let (city, region) = (json!({"city": "Paris"}), json!({"region": "Paris"}));
        assert!(!is_same(&call(&city), &call(&region)));
    }

    #[test]
    fn different_argument_count_returns_false() {
        let (one, two) = (json!({"x": "1"}), json!({"x": "1", "y": "2"}));
        assert!(!is_same(&call(&one), &call(&two)));
    }

    /// A call without the field `arguments`.
    fn bare() -> Value {
        json!({"call_id": "call-1", "name": "fn"})
    }

    #[test]
    fn null_arguments_both_sides_returns_true() {
        assert!(is_same(&bare(), &bare()));
        assert!(is_same(&bare(), &call(&Value::Null)));
    }

    #[test]
    fn one_null_arguments_returns_false() {
        assert!(!is_same(&bare(), &call(&json!({"x": "1"}))));
    }

    fn result(call_id: &str, value: &str) -> Value {
        json!([{"type": "function_result", "call_id": call_id, "result": value}])
    }

    fn is_same_result(a: Value, b: Value) -> bool {
        are_same(&message(Role::TOOL, a), &message(Role::TOOL, b))
    }

    #[test]
    fn different_result_call_id_returns_false() {
        let (first, second) = (result("call-1", "sunny"), result("call-2", "sunny"));
        assert!(!is_same_result(first, second));
    }

    #[test]
    fn different_result_value_returns_false() {
        let (sunny, rainy) = (result("call-1", "sunny"), result("call-1", "rainy"));
        assert!(!is_same_result(sunny, rainy));
    }
}

mod lists {
    use super::*;

    fn part(text: &str) -> Value {
        json!({"type": "text", "text": text})
    }

    #[test]
    fn different_content_count_returns_false() {
        assert!(!have_same(
            json!([part("one"), part("two")]),
            json!([part("one")])
        ));
    }

    #[test]
    fn mixed_content_types_in_same_order_returns_true() {
        let mut call = call(&json!({}));
        call["type"] = "function_call".into();
        let contents = json!([part("reply"), call]);
        assert!(have_same(contents.clone(), contents));
    }

    #[test]
    fn mismatched_content_type_order_returns_false() {
        let thought = json!({"type": "text_reasoning", "text": "reply"});
        let text = part("reply");
        assert!(!have_same(json!([text, thought]), json!([thought, text])));
    }

    #[test]
    fn empty_contents_lists_are_equal() {
        assert!(have_same(json!([]), json!([])));
        assert!(!have_same(json!([]), json!([part("")])));
    }
}
