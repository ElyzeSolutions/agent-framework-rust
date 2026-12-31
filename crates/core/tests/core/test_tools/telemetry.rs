//! The span and the measurement of a tool.

use std::collections::BTreeMap;

use agent_framework_core::telemetry::metrics::TOOL_DURATION;
use agent_framework_core::telemetry::{Amount, AttributeValue, Telemetry, names};
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{Json, Tool, ToolContext, ToolError, Values};
use agent_framework_testkit::{Measured, Recorder, Recording, SpanRecord};
use serde_json::{Value, json};
use tracing::Level;

use super::{Numbers, map};

const SENSITIVE: &[(&str, &str)] = &[("ENABLE_SENSITIVE_DATA", "true")];

fn context(telemetry: Telemetry, call_id: &str) -> ToolContext {
    ToolContext {
        values: Values::new().with(telemetry),
        call_id: call_id.to_owned(),
        ..ToolContext::default()
    }
}

/// Runs a tool and gives the texts of the result.
async fn run(
    recording: &Recording,
    switches: &[(&str, &str)],
    tool: &Tool,
    arguments: Value,
    call_id: &str,
) -> Result<String, ToolError> {
    let telemetry = recording.telemetry(switches).unwrap();
    let result = tool.invoke(map(arguments), context(telemetry, call_id));
    let result = result.await?;
    let texts = result.iter().filter_map(|content| content.as_text());
    Ok(texts.collect())
}

/// The only span, after a check of the facts that each tool has.
fn checked(recording: &Recording, tool: &Tool, call_id: &str) -> SpanRecord {
    assert_eq!(recording.spans().len(), 1);
    let span = recording.span("execute_tool");
    assert_eq!(span.name, format!("execute_tool {}", tool.name()));
    assert!(span.is_closed);
    for (field, value) in [
        ("otel.kind", "internal"),
        (names::OPERATION, "execute_tool"),
        (names::TOOL_NAME, tool.name()),
        (names::TOOL_CALL_ID, call_id),
        (names::TOOL_TYPE, "function"),
        (names::TOOL_DESCRIPTION, &tool.spec().description),
    ] {
        assert_eq!(span.get(field).as_deref(), Some(value), "{field}");
    }
    assert!(span.fields[names::FUNCTION_DURATION].is_f64());
    span
}

/// The only measurement, after a check that it has exactly these attributes.
fn measured(recording: &Recording, tool: &Tool, error: Option<&str>) -> Measured {
    let mut all = recording.measured(&TOOL_DURATION);
    assert_eq!(all.len(), 1);
    let one = all.remove(0);
    let mut expected: BTreeMap<_, AttributeValue> = BTreeMap::from([
        ("gen_ai.operation.name", "execute_tool".into()),
        ("gen_ai.tool.name", tool.name().into()),
        ("gen_ai.tool.type", "function".into()),
        ("agent_framework.function.name", tool.name().into()),
    ]);
    if let Some(error) = error {
        expected.insert("error.type", error.into());
    }
    assert_eq!(one.attributes, expected);
    one
}

fn add(name: &str, description: &str) -> Tool {
    Tool::new(name, description, |numbers: Numbers| async move {
        (numbers.x + numbers.y).to_string()
    })
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Expression {
    expression: String,
}

#[tokio::test]
async fn test_tool_invoke_telemetry_enabled() {
    let recording = Recorder::start();
    let tool = Tool::new(
        "telemetry_test_tool",
        "A test tool for telemetry",
        |arguments: Expression| async move { arguments.expression },
    );
    let arguments = json!({"expression": "(12345 + 67890) / 3"});
    let result = run(
        &recording,
        SENSITIVE,
        &tool,
        arguments.clone(),
        "test_call_id",
    );
    assert_eq!(result.await.unwrap(), "(12345 + 67890) / 3");
    let span = checked(&recording, &tool, "test_call_id");
    assert_eq!(span.json(names::TOOL_ARGUMENTS), Some(arguments));
    let result = span.get(names::TOOL_RESULT);
    assert_eq!(result.as_deref(), Some("(12345 + 67890) / 3"));
    let Amount::Seconds(seconds) = measured(&recording, &tool, None).amount else {
        panic!("not a time");
    };
    assert!(seconds > 0.0);
}

#[tokio::test]
async fn test_tool_invoke_telemetry_sensitive_disabled() {
    let recording = Recorder::start();
    let tool = add("telemetry_test_tool", "A test tool for telemetry");
    let result = run(
        &recording,
        &[],
        &tool,
        json!({"x": 1, "y": 2}),
        "test_call_id",
    );
    assert_eq!(result.await.unwrap(), "3");
    let span = checked(&recording, &tool, "test_call_id");
    assert_eq!(span.get(names::TOOL_ARGUMENTS), None);
    assert_eq!(span.get(names::TOOL_RESULT), None);
    measured(&recording, &tool, None);
}

#[tokio::test]
async fn test_tool_invoke_telemetry_omits_tool_call_attrs_under_baseline_semconv() {
    let recording = Recorder::start();
    let tool = add("telemetry_test_tool", "A test tool for telemetry");
    let switches = [SENSITIVE[0], ("OTEL_SEMCONV_STABILITY_OPT_IN", "")];
    let result = run(
        &recording,
        &switches,
        &tool,
        json!({"x": 1, "y": 2}),
        "test_call_id",
    );
    assert_eq!(result.await.unwrap(), "3");
    let span = checked(&recording, &tool, "test_call_id");
    assert_eq!(span.get(names::TOOL_ARGUMENTS), None);
    assert_eq!(span.get(names::TOOL_RESULT), None);
}

#[tokio::test]
async fn test_tool_invoke_telemetry_with_pydantic_args() {
    let recording = Recorder::start();
    let tool = add("pydantic_test_tool", "A test tool with Pydantic args");
    let arguments = json!({"x": 5, "y": 10});
    let result = run(
        &recording,
        SENSITIVE,
        &tool,
        arguments.clone(),
        "pydantic_call",
    );
    assert_eq!(result.await.unwrap(), "15");
    let span = checked(&recording, &tool, "pydantic_call");
    assert_eq!(span.json(names::TOOL_ARGUMENTS), Some(arguments));
}

#[tokio::test]
async fn test_tool_invoke_telemetry_with_exception() {
    const SECRET: &str = "founder-secret-token";
    for is_sensitive in [true, false] {
        let recording = Recorder::start();
        let tool = Tool::new(
            "exception_test_tool",
            "A test tool that raises an exception",
            |_: Numbers| async {
                let text = format!("Test exception for telemetry: {SECRET}");
                Err::<String, _>(ToolError::from(Error::new(ErrorKind::InvalidValue, text)))
            },
        );
        let switches = if is_sensitive { SENSITIVE } else { &[] };
        let arguments = json!({"x": 1, "y": 2});
        let result = run(
            &recording,
            switches,
            &tool,
            arguments.clone(),
            "exception_call",
        );
        let Err(ToolError::Failed(error)) = result.await else {
            panic!("the tool did not fail");
        };
        assert!(error.message().starts_with("Test exception for telemetry"));

        let errors = recording.texts(Level::ERROR);
        let text = if is_sensitive {
            format!("Function failed. Error: Test exception for telemetry: {SECRET}")
        } else {
            "Function failed: exception_test_tool (InvalidValue).".to_owned()
        };
        assert!(errors.contains(&text), "{errors:?}");
        assert_eq!(recording.everything().contains(SECRET), is_sensitive);

        let span = checked(&recording, &tool, "exception_call");
        let shown = is_sensitive.then_some(arguments);
        assert_eq!(span.json(names::TOOL_ARGUMENTS), shown);
        assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("InvalidValue"));
        assert!(span.is_error());
        let status = span.get("otel.status_description").unwrap_or_default();
        assert_eq!(status.contains(SECRET), is_sensitive);
        let lines = recording.lines();
        let event = lines.iter().find(|line| line.message == "exception");
        assert_eq!(event.is_some(), is_sensitive);
        if let Some(event) = event {
            assert!(event.is_in(&span));
            let text = event.fields["exception.message"].as_str().unwrap();
            assert!(text.contains(SECRET));
        }
        measured(&recording, &tool, Some("InvalidValue"));
    }
}

#[tokio::test]
async fn test_tool_invoke_telemetry_async_function() {
    let recording = Recorder::start();
    let tool = Tool::new(
        "async_telemetry_test",
        "An async test tool for telemetry",
        |numbers: Numbers| async move {
            tokio::task::yield_now().await;
            (numbers.x * numbers.y).to_string()
        },
    );
    let arguments = json!({"x": 3, "y": 4});
    let result = run(
        &recording,
        SENSITIVE,
        &tool,
        arguments.clone(),
        "async_call",
    );
    assert_eq!(result.await.unwrap(), "12");
    let span = checked(&recording, &tool, "async_call");
    assert_eq!(span.json(names::TOOL_ARGUMENTS), Some(arguments));
    measured(&recording, &tool, None);
}

/// Python writes the raw value as Python code. Here it is JSON.
#[tokio::test]
async fn test_invoke_skip_parsing_records_telemetry() {
    let recording = Recorder::start();
    let tool = Tool::new("raw_tool", "raw tool", |numbers: Numbers| async move {
        Json(json!({"value": numbers.x}))
    });
    let telemetry = recording.telemetry(SENSITIVE).unwrap();
    let arguments = map(json!({"x": 5, "y": 0}));
    let raw = tool.invoke_raw(arguments, context(telemetry, "raw_call"));
    let raw = raw.await.unwrap();
    assert_eq!(raw, json!({"value": 5}));
    let span = checked(&recording, &tool, "raw_call");
    assert_eq!(span.json(names::TOOL_RESULT), Some(json!({"value": 5})));
}

#[tokio::test]
async fn test_invoke_default_path_records_parsed_telemetry() {
    let recording = Recorder::start();
    let tool = Tool::new("parsed_tool", "parsed", |_: super::Nothing| async {
        Json(7)
    });
    let tool = tool.with_result_parser(|value| format!("parsed:{value}"));
    let result = run(&recording, SENSITIVE, &tool, json!({}), "parsed_call");
    assert_eq!(result.await.unwrap(), "parsed:7");
    let span = checked(&recording, &tool, "parsed_call");
    assert_eq!(span.get(names::TOOL_RESULT).as_deref(), Some("parsed:7"));
}
