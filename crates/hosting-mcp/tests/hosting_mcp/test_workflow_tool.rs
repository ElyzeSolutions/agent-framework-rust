//! `tests/hosting_mcp/test_workflow_tool.py`

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::WorkflowState;
use agent_framework_hosting_mcp::rmcp::model::{
    CallToolRequestParams, CallToolResult, ErrorCode, ErrorData,
};
use agent_framework_hosting_mcp::{WorkflowMcpTool, mcp_from_workflow};
use agent_framework_testkit::{Logs, in_time};
use agent_framework_workflows::{
    Context, DataType, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::common::{arguments, text};
use crate::test_agent_tool::validation::{Way, connect};

const SECRET: &str = "secret endpoint https://internal";

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct WorkflowInput {
    text: String,
    repeat: usize,
}

impl WorkflowData for WorkflowInput {
    fn data_type() -> DataType {
        DataType::named("workflow_input")
    }
}

/// A list with an id of its own.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(extend("$id" = "https://example.invalid/batch"))]
struct WorkflowInputBatch(Vec<WorkflowInput>);

impl WorkflowData for WorkflowInputBatch {
    fn data_type() -> DataType {
        DataType::named("workflow_input_batch")
    }
}

/// A workflow with one step from an input to an output.
fn step<I: WorkflowData, O: WorkflowData>(
    name: &'static str,
    work: fn(I) -> Result<O>,
) -> WorkflowState {
    let build = move || -> Result<Workflow> {
        let step = Executor::function(name, move |input: I, ctx: Context<(), O>| async move {
            ctx.output(work(input)?);
            Ok(())
        })?;
        let build = WorkflowBuilder::new(&step).name(name);
        build
            .description("Repeat text a requested number of times.")
            .build()
    };
    WorkflowState::new(name, move || std::future::ready(build()))
}

fn repeating() -> WorkflowMcpTool {
    let state = step("Repeat Workflow", |input: WorkflowInput| {
        Ok(input.text.repeat(input.repeat))
    });
    let tool = WorkflowMcpTool::builder::<WorkflowInput>(state);
    tool.name("repeat_text").build().unwrap()
}

fn asking() -> Result<Workflow> {
    let review = Executor::builder("review")
        .on(|_: WorkflowInput, ctx: Context<(), String>| async move {
            ctx.ask::<Value, bool>(json!({"question": "Approve?"}));
            Ok(())
        })
        .on_answer(|_: Value, _: bool, _: Context<(), String>| async move { Ok(()) })
        .build()?;
    WorkflowBuilder::new(&review).name("review").build()
}

async fn call(
    tool: &WorkflowMcpTool,
    name: &str,
    json: &Value,
) -> Result<CallToolResult, ErrorData> {
    in_time(tool.call_tool(name, arguments(json), &StopToken::new())).await
}

async fn schema(tool: &WorkflowMcpTool) -> Value {
    let list = tool.list_tools().await.unwrap();
    Value::Object((*list.tools[0].input_schema).clone())
}

#[tokio::test]
async fn test_workflow_tool_derives_object_schema_and_runs_workflow() {
    let tool = repeating();

    let list = tool.list_tools().await.unwrap();
    let result = call(&tool, "repeat_text", &json!({"text": "go", "repeat": 2})).await;

    let description = list.tools[0].description.as_deref();
    assert_eq!(
        description,
        Some("Repeat text a requested number of times.")
    );
    let schema = schema(&tool).await;
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["properties"]["text"]["type"], "string");
    assert_eq!(schema["properties"]["repeat"]["type"], "integer");
    let mut required: Vec<_> = schema["required"].as_array().unwrap().clone();
    required.sort_by_key(Value::to_string);
    assert_eq!(required, ["repeat", "text"]);
    assert_eq!(text(&result.unwrap()), "gogo");
}

#[tokio::test]
async fn test_workflow_tool_wraps_primitive_input() {
    let state = step("uppercase", |value: String| Ok(value.to_uppercase()));
    let tool = WorkflowMcpTool::builder::<String>(state).argument("text");
    let tool = tool.build().unwrap();

    let expected = json!({
        "type": "object",
        "properties": {"text": {"type": "string"}},
        "required": ["text"],
        "additionalProperties": false,
    });
    assert_eq!(schema(&tool).await, expected);
    let result = call(&tool, "uppercase", &json!({"text": "hello"})).await;
    assert_eq!(text(&result.unwrap()), "HELLO");
}

#[tokio::test]
async fn test_workflow_tool_wrapped_input_keeps_defs_resolvable() {
    let state = step("total", |values: Vec<WorkflowInput>| {
        let total: usize = values.iter().map(|value| value.repeat).sum();
        Ok(total.to_string())
    });
    let tool = WorkflowMcpTool::builder::<Vec<WorkflowInput>>(state).argument("values");
    let tool = tool.build().unwrap();

    let schema = schema(&tool).await;
    assert!(schema["$defs"]["WorkflowInput"].is_object(), "{schema}");
    assert!(schema["properties"]["values"].get("$defs").is_none());
    // The call checks its arguments with this schema.
    let error = call(&tool, "total", &json!({"values": [{"text": "a"}]})).await;
    assert_eq!(error.unwrap_err().code, ErrorCode::INVALID_PARAMS);
    let arguments = json!({"values": [{"text": "a", "repeat": 2}]});
    let result = call(&tool, "total", &arguments).await.unwrap();
    assert_eq!(text(&result), "2");
}

#[tokio::test]
async fn test_workflow_tool_wrapped_input_with_own_id_keeps_its_defs() {
    let state = step("batch", |values: WorkflowInputBatch| {
        Ok(values.0.len().to_string())
    });
    let tool = WorkflowMcpTool::builder::<WorkflowInputBatch>(state).argument("values");
    let tool = tool.build().unwrap();

    let schema = schema(&tool).await;
    assert!(schema.get("$defs").is_none(), "{schema}");
    assert!(schema["properties"]["values"]["$defs"]["WorkflowInput"].is_object());
    let arguments = json!({"values": [{"text": "a", "repeat": 2}]});
    let result = call(&tool, "batch", &arguments).await.unwrap();
    assert_eq!(text(&result), "1");
}

#[tokio::test]
async fn test_workflow_tool_serializes_structured_output_as_json_text() {
    let state = step("structured", |value: String| Ok(json!({"value": value})));
    let tool = WorkflowMcpTool::builder::<String>(state).build().unwrap();

    let result = call(&tool, "structured", &json!({"input": "hello"})).await;

    assert_eq!(text(&result.unwrap()), r#"{"value":"hello"}"#);
}

#[tokio::test]
async fn test_workflow_tool_rejects_unhandled_external_input_requests() {
    let input = WorkflowInput {
        text: "go".into(),
        repeat: 2,
    };
    let result = in_time(async { asking().unwrap().run(input).await }).await;
    let error = mcp_from_workflow(&result.unwrap()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::UserInputRequired);
    assert!(error.to_string().contains("requires external input"));
}

#[tokio::test]
async fn test_workflow_tool_rejects_unknown_tool_name() {
    let arguments = json!({"text": "go", "repeat": 2});
    let error = call(&repeating(), "unknown", &arguments).await.unwrap_err();
    assert!(error.message.contains("Unknown MCP tool"));
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
}

#[tokio::test]
async fn test_workflow_tool_rejects_invalid_input() {
    let arguments = json!({"text": "go", "repeat": "not-a-number"});
    let error = call(&repeating(), "repeat_text", &arguments).await;
    let error = error.unwrap_err();
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    let text = error.message;
    assert!(text.contains("$.repeat (failed 'type')"), "{text}");
    assert!(!text.contains("not-a-number"), "{text}");
}

/// The caller and the log do not learn the reason.
async fn fails_in_general(state: WorkflowState) {
    let logs = Logs::start();
    let tool = WorkflowMcpTool::builder::<WorkflowInput>(state).name("repeat_text");
    let tool = tool.build().unwrap();

    let result = call(&tool, "repeat_text", &json!({"text": "go", "repeat": 2})).await;

    let result = result.unwrap();
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "Error executing tool repeat_text");
    let lines = logs.texts().join("\n");
    assert!(lines.contains("error_type="), "{lines}");
    assert!(!lines.contains("secret endpoint"), "{lines}");
}

#[tokio::test]
async fn test_workflow_tool_returns_generic_error_result_on_execution_failure() {
    let state = step("broken", |_: WorkflowInput| -> Result<String> {
        Err(Error::new(ErrorKind::Agent, SECRET))
    });
    fails_in_general(state).await;
}

#[tokio::test]
async fn test_workflow_tool_returns_generic_error_result_when_factory_fails() {
    let make = async || Err::<Workflow, _>(Error::new(ErrorKind::Agent, SECRET));
    fails_in_general(WorkflowState::new("broken", make)).await;
}

#[tokio::test]
async fn test_workflow_tool_returns_error_result_when_workflow_requests_external_input() {
    let state = WorkflowState::new("review", async || asking());
    let tool = WorkflowMcpTool::builder::<WorkflowInput>(state).name("repeat_text");
    let tool = tool.build().unwrap();

    let result = call(&tool, "repeat_text", &json!({"text": "go", "repeat": 2})).await;

    let result = result.unwrap();
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("requires external input"));
}

#[tokio::test]
async fn test_workflow_tool_serves_both_protocol_eras() {
    for (way, version) in [(Way::Auto, "2026-07-28"), (Way::Legacy, "2025-11-25")] {
        let (client, _task) = connect(repeating().into(), way).await;
        let list = in_time(client.list_tools(None)).await.unwrap();
        let mut request = CallToolRequestParams::new("repeat_text");
        request.arguments = arguments(&json!({"text": "go", "repeat": 2}));
        let result = in_time(client.call_tool(request)).await.unwrap();

        let server = client.peer_info().unwrap();
        assert_eq!(server.protocol_version.as_str(), version);
        let names: Vec<_> = list.tools.iter().map(|tool| &*tool.name).collect();
        assert_eq!(names, ["repeat_text"]);
        assert_ne!(result.is_error, Some(true));
        assert_eq!(text(&result), "gogo");
    }
}
