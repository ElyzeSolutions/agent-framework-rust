//! Two parts of one function call become one call.

use agent_framework_types::{Arguments, Content, ErrorKind, FunctionCall, MergeMode, Result};
use serde_json::json;

use super::object;

fn part(arguments: impl Into<Arguments>) -> FunctionCall {
    FunctionCall::new("1", "f", arguments)
}

fn with_id(id: &str, arguments: &str) -> FunctionCall {
    FunctionCall {
        id: Some(id.to_owned()),
        ..part(arguments)
    }
}

fn named(name: &str, arguments: &str) -> FunctionCall {
    FunctionCall::new("1", name, arguments)
}

fn sum(first: impl Into<Content>, later: impl Into<Content>) -> Result<Content> {
    let mut first = first.into();
    first.join(later.into())?;
    Ok(first)
}

fn joined(first: impl Into<Content>, later: impl Into<Content>) -> FunctionCall {
    let content = sum(first, later).unwrap();
    content.as_function_call().unwrap().clone()
}

fn refused(first: FunctionCall, later: FunctionCall) -> ErrorKind {
    sum(first, later).unwrap_err().kind()
}

fn snapshot(call: FunctionCall) -> Content {
    Content::from(call).with_merge_mode(MergeMode::Replace)
}

#[test]
fn test_function_call_content_add_merging_and_errors() {
    let text = joined(part("abc"), part("def"));
    assert_eq!(text.arguments, Some("abcdef".into()));
    let both = joined(part(object(json!({"x": 1}))), part(object(json!({"y": 2}))));
    assert_eq!(both.arguments, Some(object(json!({"x": 1, "y": 2})).into()));

    let informational = FunctionCall {
        informational_only: true,
        ..part("{\"x\":")
    };
    let call = sum(informational, part("1}")).unwrap();
    assert!(call.is_informational());

    // The last part has no arguments. It only says that a person must answer.
    let mut metadata = Content::from(FunctionCall {
        arguments: None,
        ..with_id("1", "")
    });
    metadata.user_input_request = true;
    let content = sum(call, metadata).unwrap();
    assert!(content.user_input_request);
    let call = content.as_function_call().unwrap();
    assert_eq!(call.arguments, Some("{\"x\":1}".into()));
    assert_eq!(call.id.as_deref(), Some("1"));

    let two_forms = refused(part("abc"), part(object(json!({"y": 2}))));
    assert_eq!(two_forms, ErrorKind::InvalidType);
    let two_calls = refused(part("abc"), FunctionCall::new("2", "f", "def"));
    assert_eq!(two_calls, ErrorKind::Content);
    let error = sum(
        with_id("occurrence-a", "abc"),
        with_id("occurrence-b", "def"),
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AdditionMismatch);
    assert!(error.to_string().contains("different ids"), "{error}");

    // A part without a name has an empty name.
    let nameless = || named("", "{\"a\":");
    let weather = || named("get_weather", "1}");
    assert_eq!(joined(nameless(), weather()).name, "get_weather");
    assert_eq!(joined(weather(), nameless()).name, "get_weather");
    assert_eq!(joined(named("", ""), named("", "")).name, "");

    let hosted = FunctionCall {
        hosted: true,
        server_name: Some("provider".to_owned()),
        ..part("{}")
    };
    let call = joined(part(""), hosted);
    assert!(call.hosted);
    assert_eq!(call.server_name.as_deref(), Some("provider"));

    let full = snapshot(with_id("occurrence", "{\"x\": 1}"));
    let call = joined(with_id("occurrence", "{\"x\":"), full);
    assert_eq!(call.arguments, Some("{\"x\": 1}".into()));
    assert_eq!(call.id.as_deref(), Some("occurrence"));

    // The full text of a call can change its name, but it can never make a hosted call a local one.
    let old = FunctionCall {
        hosted: true,
        id: Some("occurrence".to_owned()),
        ..named("old_tool", "{}")
    };
    let new = FunctionCall {
        id: Some("occurrence".to_owned()),
        ..named("new_tool", "{}")
    };
    let call = joined(old, snapshot(new));
    assert_eq!(call.name, "new_tool");
    assert!(call.hosted);
}
