//! Checking and converting arguments.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Json, Tool};
use serde_json::{Value, json};

use super::{argument_error, call};

/// The search tool of the Python tests, with a schema that the program wrote.
fn search() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"query": {"type": "string"}, "max_results": {"type": "integer"}},
        "required": ["query"],
    });
    Tool::with_schema(
        "search",
        "Search tool",
        schema,
        async |arguments: JsonMap, _| {
            let most = arguments.get("max_results").and_then(Value::as_i64);
            let query = arguments["query"].as_str().unwrap_or_default();
            format!("{query}:{}", most.unwrap_or(10))
        },
    )
}

/// A tool that keeps the argument `name` as it arrives.
fn recorder(name: &'static str, schema: Value) -> (Tool, Arc<Mutex<Vec<Value>>>) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&received);
    let tool = Tool::with_schema("recorder", "", schema, move |arguments: JsonMap, _| {
        store.lock().unwrap().push(arguments[name].clone());
        std::future::ready("ok")
    });
    (tool, received)
}

#[tokio::test]
async fn test_tool_decorator_with_json_schema_invoke_uses_mapping() {
    let arguments = json!({"query": "hello", "max_results": 3});
    assert_eq!(call(&search(), arguments).await.unwrap(), "hello:3");
}

#[tokio::test]
async fn test_tool_decorator_with_json_schema_invoke_missing_required() {
    let error = argument_error(&search(), json!({})).await;
    assert_eq!(error, "Missing required argument(s) for 'search': query");
}

#[tokio::test]
async fn test_tool_decorator_with_json_schema_invoke_invalid_type() {
    let error = argument_error(&search(), json!({"query": "hello", "max_results": "three"})).await;
    assert_eq!(
        error,
        "Invalid type for 'max_results' in 'search': expected integer, got string"
    );
}

#[tokio::test]
async fn test_tool_json_schema_integer_accepts_whole_number_float() {
    let (tool, received) = recorder(
        "count",
        json!({"type": "object", "properties": {"count": {"type": "integer"}}, "required": ["count"]}),
    );
    call(&tool, json!({"count": 3.0})).await.unwrap();
    // `3` and `3.0` are two values in serde_json.
    assert_eq!(*received.lock().unwrap(), [json!(3)]);
    let error = argument_error(&tool, json!({"count": 3.5})).await;
    assert!(error.starts_with("Invalid type for 'count'"), "{error}");
}

#[tokio::test]
async fn test_tool_json_schema_nullable_integer_normalizes_whole_number_float() {
    let (tool, received) = recorder(
        "count",
        json!({"type": "object", "properties": {"count": {"type": ["integer", "null"]}}}),
    );
    call(&tool, json!({"count": 3.0})).await.unwrap();
    call(&tool, json!({"count": null})).await.unwrap();
    assert_eq!(*received.lock().unwrap(), [json!(3), Value::Null]);
}

#[tokio::test]
async fn test_tool_json_schema_number_alongside_integer_keeps_the_float() {
    let (tool, received) = recorder(
        "value",
        json!({"type": "object", "properties": {"value": {"type": ["integer", "number"]}}}),
    );
    call(&tool, json!({"value": 3.0})).await.unwrap();
    let received = received.lock().unwrap();
    assert_eq!(*received, [json!(3.0)]);
    assert!(received[0].is_f64());
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
enum Unit {
    C,
    F,
}

/// `null` is an answer of the model. Only an argument that it did not send gets the default.
#[tokio::test]
async fn test_invoke_preserves_explicit_null_argument() {
    #[expect(
        clippy::unnecessary_wraps,
        reason = "serde wants the type of the field"
    )]
    fn default_unit() -> Option<Unit> {
        Some(Unit::C)
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        location: String,
        #[serde(default = "default_unit")]
        unit: Option<Unit>,
    }
    let tool = Tool::new("get_weather", "", async |input: Input| {
        format!("{}:{:?}", input.location, input.unit)
    });
    for (arguments, text) in [
        (json!({"location": "Seattle", "unit": null}), "Seattle:None"),
        (
            json!({"location": "Seattle", "unit": "F"}),
            "Seattle:Some(F)",
        ),
        (json!({"location": "Seattle"}), "Seattle:Some(C)"),
    ] {
        assert_eq!(call(&tool, arguments).await.unwrap(), text);
    }
}

#[tokio::test]
async fn test_invoke_omitted_optional_uses_function_default() {
    fn default_unit() -> String {
        "C".to_owned()
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        location: String,
        #[serde(default = "default_unit")]
        unit: String,
    }
    let tool = Tool::new("get_weather", "", async |input: Input| {
        format!("{}:{}", input.location, input.unit)
    });
    let text = call(&tool, json!({"location": "Seattle"})).await.unwrap();
    assert_eq!(text, "Seattle:C");
}

/// A moment without a time zone, as a program would take it from a library for dates.
#[derive(Debug, PartialEq, serde::Deserialize, schemars::JsonSchema)]
#[serde(try_from = "String")]
#[schemars(with = "String")]
struct Moment([u32; 6]);

impl TryFrom<String> for Moment {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let parts: Result<Vec<u32>, _> = text.split(['-', 'T', ':']).map(str::parse).collect();
        let parts = parts.ok().and_then(|parts| parts.try_into().ok());
        parts.map(Self).ok_or_else(|| "not a moment".to_owned())
    }
}

#[derive(Debug, PartialEq, serde::Deserialize, schemars::JsonSchema)]
struct Converted {
    moment: Moment,
    tags: BTreeSet<String>,
    pair: (i64, i64),
}

fn converted() -> (Value, Converted) {
    let arguments =
        json!({"moment": "2026-01-02T03:04:05", "tags": ["b", "a", "b"], "pair": [1, 2]});
    let expected = Converted {
        moment: Moment([2026, 1, 2, 3, 4, 5]),
        tags: ["a", "b"].map(str::to_owned).into(),
        pair: (1, 2),
    };
    (arguments, expected)
}

fn capture() -> (Tool, Arc<Mutex<Vec<Converted>>>) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&received);
    let tool = Tool::new("capture", "", move |input: Converted| {
        store.lock().unwrap().push(input);
        std::future::ready("ok")
    });
    (tool, received)
}

#[tokio::test]
async fn test_invoke_converts_json_values_to_annotated_python_types() {
    let (tool, received) = capture();
    let (arguments, expected) = converted();
    call(&tool, arguments).await.unwrap();
    assert_eq!(*received.lock().unwrap(), [expected]);
}

#[tokio::test]
async fn test_invoke_still_rejects_invalid_value_for_pydantic_tool() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        moment: Moment,
    }
    let when = async |input: Input| Json(input.moment.0);
    let tool = Tool::new("when", "", when);
    let error = argument_error(&tool, json!({"moment": "not a date"})).await;
    assert!(
        error.starts_with("Invalid arguments for 'when': "),
        "{error}"
    );
}

/// Arguments that passed the check once pass it again: a middleware or a direct caller can give them back.
#[tokio::test]
async fn test_invoke_accepts_input_model_instance_with_converted_values() {
    let (tool, received) = capture();
    let (Value::Object(arguments), expected) = converted() else {
        panic!("the arguments are an object")
    };
    let checked = tool.check_arguments(arguments).unwrap();
    assert_eq!(call(&tool, Value::Object(checked)).await.unwrap(), "ok");
    assert_eq!(*received.lock().unwrap(), [expected]);
}
