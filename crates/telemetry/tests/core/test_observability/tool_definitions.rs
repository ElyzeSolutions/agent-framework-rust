//! The tools of an agent on the span of its run.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{AgentExt as _, Tool};
use serde_json::{Value, json};
use tracing::Level;

use super::agents::only_span;
use super::small_agent::SmallAgent;
use super::{BASELINE, Probe};

fn service(tool: Value) -> Tool {
    Tool::service(serde_json::from_value::<JsonMap>(tool).unwrap())
}

/// A tool of the program with a schema.
fn own(name: &str, description: &str, parameters: &Value) -> Tool {
    let run = |_: JsonMap, _| std::future::ready("done");
    Tool::with_schema(name, description, parameters.clone(), run)
}

/// What the span says about the tools, and the warnings.
async fn told(tools: Vec<Tool>) -> (Option<Value>, Vec<String>) {
    let probe = Probe::new(&[]);
    let mut agent = SmallAgent::new();
    agent.options.tools = tools;
    agent
        .run("Hello")
        .value(probe.telemetry.clone())
        .await
        .unwrap();
    let definitions = only_span(&probe).json(names::TOOL_DEFINITIONS);
    (definitions, probe.recording.texts(Level::WARN))
}

/// The definition of one tool in the form of a service.
async fn of(tool: Value) -> Value {
    let (definitions, warnings) = told(vec![service(tool)]).await;
    assert_eq!(warnings, <[&str; 0]>::default());
    let definitions = definitions.unwrap();
    assert_eq!(definitions.as_array().unwrap().len(), 1);
    definitions[0].clone()
}

#[tokio::test]
async fn test_get_span_attributes_emits_otel_tool_definitions() {
    let echo = json!({"type": "object", "properties": {"value": {"type": "string"}}, "required": ["value"]});
    let lookup = json!({"type": "object", "properties": {"id": {"type": "string"}}});
    let function = json!({"name": "lookup", "description": "Lookup by id", "parameters": lookup});
    let tools = vec![
        own("echo", "Echo input", &echo),
        service(json!({"type": "function", "function": function})),
        service(json!({"type": "web_search", "name": "web_search"})),
    ];
    let expected = json!([
        {"type": "function", "name": "echo", "description": "Echo input", "parameters": echo},
        {"type": "function", "name": "lookup", "description": "Lookup by id", "parameters": lookup},
        {"type": "web_search", "name": "web_search"},
    ]);
    assert_eq!(told(tools).await.0, Some(expected));
}

#[tokio::test]
async fn test_get_span_attributes_omits_tool_definitions_when_unparseable() {
    let tool = service(json!({"kind": "not_an_otel_tool"}));
    assert_eq!(told(vec![tool]).await.0, None);
}

/// A value of JSON always has a text in Rust. A tool without a type is the one that cannot be told.
#[tokio::test]
async fn test_get_span_attributes_skips_and_names_unserializable_tool() {
    let good = json!({"type": "web_search", "name": "good_tool"});
    let bad = service(json!({"name": "bad_tool"}));
    let (definitions, warnings) = told(vec![service(good.clone()), bad]).await;
    assert_eq!(definitions, Some(json!([good])));
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("bad_tool"));
}

#[tokio::test]
async fn test_get_span_attributes_omits_tool_definitions_when_all_unserializable() {
    let (definitions, warnings) = told(vec![service(json!({"name": "bad_tool"}))]).await;
    assert_eq!(definitions, None);
    assert!(warnings[0].contains("bad_tool"));
}

#[tokio::test]
async fn test_serialize_tool_definitions_returns_none_for_empty_input() {
    assert_eq!(told(Vec::new()).await.0, None);
}

#[tokio::test]
async fn test_build_tool_otel_definition_function_tool_uses_otel_function_definition() {
    let numbers = json!({"x": {"type": "integer"}, "y": {"type": "integer"}});
    let schema = json!({"type": "object", "properties": numbers, "required": ["x", "y"]});
    let (definitions, _) = told(vec![own("add", "Add two numbers", &schema)]).await;
    let expected = json!([{"type": "function", "name": "add", "description": "Add two numbers", "parameters": schema}]);
    assert_eq!(definitions, Some(expected));
}

#[tokio::test]
async fn test_build_tool_otel_definition_flattens_openai_chat_completions_function_spec() {
    let parameters = json!({
        "type": "object",
        "properties": {"user_id": {"type": "string"}},
        "required": ["user_id"],
    });
    let mut function = json!({
        "name": "lookup_user",
        "description": "Look up a user by id",
        "parameters": parameters,
        "strict": true,
    });
    let definition = of(json!({"type": "function", "function": function})).await;
    function.as_object_mut().unwrap().remove("strict");
    function["type"] = "function".into();
    assert_eq!(definition, function);
}

#[tokio::test]
async fn test_build_tool_otel_definition_keeps_only_relevant_fields_for_hosted_tool_dicts() {
    let tool = json!({"type": "web_search", "name": "web_search", "max_results": 5});
    let expected = json!({"type": "web_search", "name": "web_search"});
    assert_eq!(of(tool).await, expected);
}

#[tokio::test]
async fn test_build_tool_otel_definition_falls_back_to_type_when_name_missing() {
    let expected = json!({"type": "code_interpreter", "name": "code_interpreter"});
    assert_eq!(of(json!({"type": "code_interpreter"})).await, expected);
}

#[tokio::test]
async fn test_build_tool_otel_definition_omits_secrets_from_mcp_tool_spec() {
    let tool = json!({
        "type": "mcp",
        "name": "github_mcp",
        "description": "GitHub MCP server",
        "server_url": "https://mcp.example.com",
        "authorization": "super-secret-oauth-token",
        "headers": {"Authorization": "Bearer super-secret-oauth-token"},
    });
    let expected = json!({"type": "mcp", "name": "github_mcp", "description": "GitHub MCP server"});
    assert_eq!(of(tool).await, expected);
}

#[tokio::test]
async fn test_build_tool_otel_definition_warns_when_type_missing() {
    let (definitions, warnings) = told(vec![service(json!({"kind": "not_an_otel_tool"}))]).await;
    assert_eq!(definitions, None);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("has no type"));
}

#[tokio::test]
async fn test_get_span_attributes_omits_post_v1_36_attributes_under_baseline_semconv() {
    let probe = Probe::new(BASELINE);
    let mut agent = SmallAgent::new();
    let tool = service(json!({"type": "web_search", "name": "web_search"}));
    agent.options.tools = vec![tool];
    agent
        .run("Hello")
        .value(probe.telemetry.clone())
        .await
        .unwrap();
    let span = only_span(&probe);
    assert_eq!(span.get(names::CHOICE_COUNT).as_deref(), Some("1"));
    assert_eq!(
        span.get(names::SYSTEM).as_deref(),
        Some("test_agent_system")
    );
    for later in [
        names::PROVIDER_NAME,
        names::TOOL_DEFINITIONS,
        names::INPUT_MESSAGES,
        names::OUTPUT_MESSAGES,
    ] {
        assert_eq!(span.get(later), None, "{later}");
    }
}
