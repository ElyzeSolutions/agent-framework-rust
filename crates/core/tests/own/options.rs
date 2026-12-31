//! Limits of the options that no test of Python covers.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatOptions, Instructions, ToolChoice};
use serde_json::json;

/// Python reads all of these in the same way.
#[test]
fn a_tool_choice_can_name_no_function() {
    let read = |json| ToolChoice::from_json(&json);
    let any = read(json!({"mode": "required", "required_function_name": null}));
    assert_eq!(any.unwrap(), Some(ToolChoice::REQUIRED));
    let both = json!({"mode": "required", "required_function_name": "f", "allowed_tools": ["g"]});
    assert_eq!(read(both.clone()).unwrap().unwrap().to_json(), both);
    for wrong in [
        json!({"mode": "auto", "required_function_name": null}),
        json!({"mode": "auto", "allowed_tools": null}),
        json!({"mode": null}),
        json!({}),
        json!([]),
        json!(""),
        json!("AUTO"),
    ] {
        assert!(read(wrong.clone()).is_err(), "{wrong}");
    }
}

/// A value that is set counts, also when it is zero or an empty list. An empty map says nothing.
#[test]
fn a_small_value_is_a_value() {
    let map = |key: &str| JsonMap::from_iter([(key.to_owned(), json!(1))]);
    let base = ChatOptions {
        stop: Some(vec!["a".to_owned()]),
        temperature: Some(0.5),
        store: Some(true),
        metadata: map("a"),
        extra: map("a"),
        instructions: Some("a".into()),
        ..ChatOptions::default()
    };
    let over = ChatOptions {
        stop: Some(Vec::new()),
        temperature: Some(0.0),
        store: Some(false),
        extra: map("b"),
        instructions: Some(" ".into()),
        ..ChatOptions::default()
    };
    let merged = base.merge(&over);
    assert_eq!(merged.stop, Some(Vec::new()));
    assert_eq!(merged.temperature, Some(0.0));
    assert_eq!(merged.store, Some(false));
    assert_eq!(merged.metadata, map("a"));
    assert_eq!(merged.extra.len(), 2);
    assert_eq!(merged.instructions, Some(Instructions::from("a\n ")));
    assert_eq!(base.extra, map("a"));
}

#[test]
fn a_number_that_is_no_number_is_refused() {
    let options = |temperature| ChatOptions {
        temperature: Some(temperature),
        ..ChatOptions::default()
    };
    for good in [0.0, -0.0, 2.0] {
        options(good).validate().unwrap();
    }
    for wrong in [f64::NAN, f64::INFINITY, -0.1, 2.1] {
        options(wrong).validate().unwrap_err();
    }
}
