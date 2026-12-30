//! Results, saved forms and lists of tools: rules that no test of the Python version checks.

use agent_framework_core::types::{Content, ErrorKind, JsonMap, ToolOutput};
use agent_framework_core::{IntoToolOutput, IntoTools, Json, Tool, schema_of};
use serde_json::{Value, json};

fn text(value: impl IntoToolOutput) -> String {
    let contents = value.into_tool_output().unwrap();
    assert_eq!(contents.len(), 1);
    contents[0].as_text().unwrap().to_owned()
}

/// Checked with `json.dumps` of Python 3.13.
#[test]
fn the_text_is_the_one_of_python() {
    #[derive(serde::Serialize)]
    struct Mixed {
        z: Vec<u8>,
        a: Option<bool>,
        letters: &'static str,
        numbers: [f64; 4],
        empty: [u8; 0],
    }
    let mixed = Mixed {
        z: vec![1, 2],
        a: None,
        letters: "é\"\\\n\u{7f}😀",
        numbers: [1.0, 0.1, 1e16, 1e-5],
        empty: [],
    };
    let expected = concat!(
        r#"{"z": [1, 2], "a": null, "letters": "\u00e9\"\\\n\u007f\ud83d\ude00", "#,
        r#""numbers": [1.0, 0.1, 1e+16, 1e-05], "empty": []}"#
    );
    assert_eq!(text(Json(mixed)), expected);
}

#[test]
fn simple_values_are_their_json_text() {
    assert_eq!(text(true), "true");
    assert_eq!(text(3), "3");
    assert_eq!(text(1.5), "1.5");
    assert_eq!(text(json!({})), "{}");
    assert_eq!(Some(3).into_value().unwrap(), json!(3));
    assert_eq!(().into_value().unwrap(), Value::Null);
}

#[test]
fn the_model_never_sees_the_data_of_the_program_in_a_content() {
    let secret = Content::text("hi").with_property("tenant", "secret");
    let nested = ToolOutput::List(vec![ToolOutput::List(vec![secret.clone().into()])]);
    let visible: Value = serde_json::from_str(&text(nested)).unwrap();
    assert_eq!(visible, json!([[{"type": "text", "text": "hi"}]]));
    let raw = vec![secret.clone(), Content::text("x")]
        .into_value()
        .unwrap();
    assert!(!raw.to_string().contains("secret"));
    // The program itself still has it.
    let contents = secret.clone().into_tool_output().unwrap();
    assert_eq!(contents, [secret]);
}

#[test]
fn a_saved_tool_keeps_its_facts_and_starts_its_counters_again() {
    let saved = json!({
        "type": "function_tool",
        "name": "pay",
        "description": "Pays.",
        "kind": "shell",
        "approval_mode": "always_require",
        "max_invocations": 3,
        "invocation_count": 2,
        "max_invocation_exceptions": 1,
        "invocation_exception_count": 1,
        "input_model": {"properties": {}, "type": "object"},
    });
    let tool = Tool::from_json(saved.as_object().unwrap()).unwrap();
    assert!(tool.spec().needs_approval);
    let mut expected = saved;
    expected["invocation_count"] = json!(0);
    expected["invocation_exception_count"] = json!(0);
    assert_eq!(Value::Object(tool.to_json()), expected);
}

#[test]
fn a_wrong_saved_tool_is_an_error() {
    for (json, text) in [
        (
            json!({"type": "other", "name": "a"}),
            "Type mismatch: expected 'function_tool', got 'other'",
        ),
        (
            json!({"name": "a", "max_invocations": 0}),
            "max_invocations must be at least 1 or None.",
        ),
        (
            json!({"name": "a", "max_invocation_exceptions": -1}),
            "max_invocation_exceptions must be at least 1 or None.",
        ),
        (
            json!({"name": "a", "approval_mode": "always_requires"}),
            "approval_mode must be 'always_require' or 'never_require'.",
        ),
        (json!({"type": "function_tool"}), "A tool must have a name."),
    ] {
        let error = Tool::from_json(json.as_object().unwrap()).unwrap_err();
        assert_eq!(
            (error.kind(), error.message()),
            (ErrorKind::InvalidValue, text)
        );
    }
}

#[test]
fn a_tool_of_the_service_goes_out_as_it_came() {
    let json = json!({"type": "mcp", "name": "x", "future": {"b": 1, "a": 2}});
    let Value::Object(fields) = json.clone() else {
        panic!("an object")
    };
    let tool = Tool::service(fields.clone());
    // Only a function has a name that must be unique.
    assert_eq!(tool.name(), "");
    assert_eq!(tool.to_function_json(), json);
    assert_eq!(tool.to_json(), fields);
    for named in [
        json!({"type": "function", "name": "add"}),
        json!({"type": "function", "function": {"name": "add"}}),
    ] {
        let Value::Object(fields) = named else {
            panic!("an object")
        };
        assert_eq!(Tool::service(fields).name(), "add");
    }
}

#[test]
fn a_copy_of_the_schema_can_change_without_the_tool() {
    let tool = Tool::declaration("a", "", json!({"type": "object"}));
    let mut wire = tool.to_function_json();
    wire["function"]["parameters"]["additionalProperties"] = json!(false);
    assert_eq!(*tool.spec().parameters, json!({"type": "object"}));
}

#[test]
fn nothing_gives_no_tools() {
    assert!(None::<Tool>.into_tools().is_empty());
    assert!(Vec::<Tool>::new().into_tools().is_empty());
}

#[test]
fn the_schema_of_a_type_has_no_format_for_numbers() {
    #[derive(schemars::JsonSchema)]
    #[expect(dead_code, reason = "only the schema counts")]
    struct Input {
        many: Vec<u32>,
        maybe: Option<f64>,
        map: std::collections::BTreeMap<String, i64>,
    }
    assert!(!schema_of::<Input>().to_string().contains("format"));
    assert_eq!(schema_of::<JsonMap>()["properties"], json!({}));
}
