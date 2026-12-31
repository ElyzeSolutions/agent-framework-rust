//! The span of a tool.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_core::{Tool, ToolContext, ToolError, Values};
use agent_framework_testkit::{Recorder, SpanRecord};
use serde_json::{Value, json};

const SENSITIVE: &[(&str, &str)] = &[("ENABLE_SENSITIVE_DATA", "true")];

/// A tool that gives its argument `text` back.
fn echo(name: &str, description: &str) -> Tool {
    let run = async |arguments: JsonMap, _| {
        let text = arguments.get("text").and_then(Value::as_str);
        text.unwrap_or_default().to_owned()
    };
    Tool::with_schema(name, description, json!({"type": "object"}), run)
}

/// Runs the tool alone and gives its span.
async fn span_of(tool: &Tool, switches: &[(&str, &str)], call: &str, input: Value) -> SpanRecord {
    let recording = Recorder::start();
    let context = ToolContext {
        values: Values::new().with(recording.telemetry(switches).unwrap()),
        call_id: call.to_owned(),
        ..ToolContext::default()
    };
    let Value::Object(arguments) = input else {
        panic!("not an object")
    };
    let _ = tool.invoke(arguments, context).await;
    recording.span("execute_tool")
}

#[tokio::test]
async fn test_start_span_basic() {
    let tool = echo("test_function", "Test function description");
    let span = span_of(&tool, &[], "", json!({})).await;
    assert_eq!(span.name, "execute_tool test_function");
    let get = |name| span.get(name).unwrap();
    assert_eq!(get(names::OPERATION), "execute_tool");
    assert_eq!(get(names::TOOL_NAME), "test_function");
    assert_eq!(get(names::TOOL_DESCRIPTION), "Test function description");
    assert_eq!(get(names::TOOL_CALL_ID), "unknown");
}

#[tokio::test]
async fn test_start_span_with_tool_call_id() {
    let tool = echo("test_function", "Test function");
    let span = span_of(&tool, &[], "test_call_123", json!({})).await;
    assert_eq!(span.name, "execute_tool test_function");
    let get = |name| span.get(name).unwrap();
    assert_eq!(get(names::TOOL_CALL_ID), "test_call_123");
    assert_eq!(get(names::OPERATION), "execute_tool");
    assert_eq!(get(names::TOOL_NAME), "test_function");
    assert_eq!(get(names::TOOL_DESCRIPTION), "Test function");
    assert_eq!(get(names::TOOL_TYPE), "function");
}

#[tokio::test]
async fn test_function_call_with_error_handling() {
    const SECRET: &str = "founder-secret-token";
    let fail = async |_: JsonMap, _| {
        let text = format!("Function execution failed: {SECRET}");
        Err::<String, ToolError>(Error::new(ErrorKind::InvalidValue, text).into())
    };
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("failing_function", "A function that fails", schema, fail);
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let input = json!({"param": "test_value"});
        let span = span_of(&tool, switches, "test_call_456", input).await;
        assert_eq!(span.name, "execute_tool failing_function");
        assert!(span.is_error());
        let kind = span.get(names::ERROR_TYPE);
        assert_eq!(kind.as_deref(), Some("InvalidValue"));
        assert_eq!(format!("{span:?}").contains(SECRET), is_sensitive);
    }
}

#[tokio::test]
async fn test_tool_arguments_preserves_non_ascii_characters() {
    let tool = echo("greet", "Greet with a message.");
    let input = json!({"text": "안녕하세요"});
    let span = span_of(&tool, SENSITIVE, "", input.clone()).await;
    assert!(
        span.get(names::TOOL_ARGUMENTS)
            .unwrap()
            .contains("안녕하세요")
    );
    assert_eq!(span.json(names::TOOL_ARGUMENTS), Some(input));
}

#[tokio::test]
async fn test_tool_result_preserves_non_ascii_characters() {
    let tool = echo("echo", "Echo the text back.");
    let span = span_of(&tool, SENSITIVE, "", json!({"text": "مرحبا بالعالم"})).await;
    assert_eq!(span.get(names::TOOL_RESULT).unwrap(), "مرحبا بالعالم");
}

#[tokio::test]
async fn test_tool_arguments_pydantic_preserves_non_ascii_characters() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Greeting {
        message: String,
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Arguments {
        greeting: Greeting,
    }
    let tool = Tool::new("greet_with_model", "", async |arguments: Arguments| {
        format!("Greeted: {}", arguments.greeting.message)
    });
    let input = json!({"greeting": {"message": "こんにちは"}});
    let span = span_of(&tool, SENSITIVE, "", input.clone()).await;
    assert!(
        span.get(names::TOOL_ARGUMENTS)
            .unwrap()
            .contains("こんにちは")
    );
    assert_eq!(span.json(names::TOOL_ARGUMENTS), Some(input));
    assert_eq!(span.get(names::TOOL_RESULT).unwrap(), "Greeted: こんにちは");
}
