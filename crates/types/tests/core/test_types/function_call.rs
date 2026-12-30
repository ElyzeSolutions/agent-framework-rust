//! Function calls: who runs them, their arguments, and the merge mode.

use agent_framework_types::{Arguments, Content, FunctionCall, JsonMap, MergeMode};
use serde_json::{Value, json};

use super::{object, read, read_error, reread};
use crate::logs::logs_of;

fn call(content: &Content) -> &FunctionCall {
    content.as_function_call().unwrap()
}

/// The arguments of a call as an object, or nothing when it has none.
fn parsed(arguments: Option<Arguments>) -> Option<JsonMap> {
    let content = Content::from(FunctionCall {
        arguments,
        ..FunctionCall::new("1", "f", "")
    });
    content.arguments().map(Arguments::to_map)
}

fn parsed_text(arguments: &str) -> Value {
    Value::Object(parsed(Some(arguments.into())).unwrap())
}

#[test]
fn test_function_call_content() {
    let arguments = object(json!({"param1": "value1"}));
    let content = Content::function_call("1", "example_function", arguments.clone());
    assert_eq!(content.type_name(), "function_call");
    assert_eq!(call(&content).name, "example_function");
    assert_eq!(content.arguments(), Some(&Arguments::Map(arguments)));
    assert!(!content.is_informational());
}

#[test]
fn test_content_merge_mode_validation_and_serialization() {
    let content = Content::text("snapshot").with_merge_mode(MergeMode::Replace);
    assert_eq!(content.to_json()["merge_mode"], "replace");
    assert_eq!(reread(&content).merge_mode, Some(MergeMode::Replace));

    let error = read_error(json!({"type": "text", "merge_mode": "invalid"}));
    assert!(error.contains("'merge_mode'"), "{error}");
    let result = json!({"type": "function_result", "call_id": "call", "result": "done", "merge_mode": "append"});
    let error = read_error(result);
    assert!(error.contains("does not support merge_mode"), "{error}");
    let result = Content::function_result("call", "done").with_merge_mode(MergeMode::Append);
    assert_eq!(result.merge_mode, None);
}

#[test]
fn test_function_call_hosted_serialization_and_legacy_inference() {
    let local = Content::function_call("local", "f", "");
    assert!(!call(&local).hosted);
    assert_eq!(local.to_json()["hosted"], false);

    let described = Content::from(FunctionCall {
        server_name: Some("provider".into()),
        ..FunctionCall::new("described-local", "f", "")
    });
    let restored = reread(&described);
    assert!(!call(&restored).hosted);
    assert_eq!(call(&restored).server_name.as_deref(), Some("provider"));

    let hosted = Content::from(FunctionCall {
        hosted: true,
        server_name: Some("provider".into()),
        ..FunctionCall::new("hosted", "f", "")
    })
    .with_property("server_label", "provider");
    let (restored, logs) = logs_of(|| reread(&hosted));
    assert!(call(&restored).hosted);
    assert_eq!(call(&restored).server_name.as_deref(), Some("provider"));
    assert_eq!(logs, [""; 0]);

    let (legacy, logs) = logs_of(|| {
        read(
            json!({"type": "function_call", "call_id": "legacy", "name": "f",
            "additional_properties": {"server_label": "provider"}}),
        )
    });
    assert!(call(&legacy).hosted);
    assert_eq!(call(&legacy).server_name.as_deref(), Some("provider"));
    assert_eq!(logs.len(), 1, "{logs:?}");
    assert!(logs[0].starts_with("WARN"), "{logs:?}");
    assert!(logs[0].contains("legacy"), "{logs:?}");
    assert!(logs[0].contains("server_label"), "{logs:?}");

    for hosted in [json!("yes"), json!(null)] {
        let error = read_error(
            json!({"type": "function_call", "call_id": "invalid", "name": "f", "hosted": hosted}),
        );
        assert!(error.contains("'hosted'"), "{error}");
        assert!(error.contains("must be true or false"), "{error}");
    }
    let error = read_error(
        json!({"type": "function_call", "call_id": "conflict", "name": "f",
        "hosted": true, "server_name": "one", "additional_properties": {"server_label": "two"}}),
    );
    assert!(error.contains("conflicts"), "{error}");
}

#[test]
fn test_function_call_content_informational_only_serialization() {
    let content = Content::from(FunctionCall {
        informational_only: true,
        ..FunctionCall::new("1", "example_function", object(json!({"param1": "value1"})))
    });
    assert!(content.is_informational());
    assert_eq!(content.to_json()["informational_only"], true);
    assert!(reread(&content).is_informational());

    let ordinary = Content::function_call("1", "f", "").to_json();
    assert!(!ordinary.contains_key("informational_only"));
    let text = Content::text("hello").to_json_with_nulls();
    assert!(!text.contains_key("informational_only"));
}

#[test]
fn test_function_call_content_parse_arguments() {
    assert_eq!(parsed_text(r#"{"a": 1, "b": 2}"#), json!({"a": 1, "b": 2}));
    assert_eq!(parsed_text("not json"), json!({"raw": "not json"}));
    let arguments = object(json!({"x": null}));
    assert_eq!(parsed(Some(arguments.clone().into())), Some(arguments));
}

#[test]
fn test_function_call_content_parse_numeric_or_list() {
    assert_eq!(parsed_text("123"), json!({"raw": 123}));
    assert_eq!(parsed_text("[1,2]"), json!({"raw": [1, 2]}));
}

#[test]
fn test_content_parse_arguments_none() {
    assert_eq!(parsed(None), None);
}

#[test]
fn test_content_parse_arguments_empty_string() {
    assert_eq!(parsed_text(""), json!({}));
}

#[test]
fn test_content_parse_arguments_valid_json() {
    assert_eq!(parsed_text(r#"{"key": "value"}"#), json!({"key": "value"}));
}

#[test]
fn test_content_parse_arguments_non_dict_json() {
    assert_eq!(
        parsed_text(r#""just a string""#),
        json!({"raw": "just a string"})
    );
}

#[test]
fn test_content_parse_arguments_invalid_json() {
    assert_eq!(
        parsed_text("not json at all"),
        json!({"raw": "not json at all"})
    );
}

#[test]
fn test_content_parse_arguments_dict_passthrough() {
    let arguments = object(json!({"key": "value", "num": 42}));
    assert_eq!(parsed(Some(arguments.clone().into())), Some(arguments));
}
