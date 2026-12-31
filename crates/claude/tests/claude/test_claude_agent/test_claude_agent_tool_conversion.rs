use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{AgentExt, Json, Tool};
use agent_framework_testkit::{failing_tool, in_time, tool};
use serde_json::{Value, json};

use super::greet;
use crate::fake::{FakeClaude, calls, result, result_text, to_tools};

/// Asks the tools of an agent one thing.
async fn answer(tools: Vec<Tool>, question: Value) -> (FakeClaude, Value) {
    let fake = FakeClaude::saying([question, result("s-1", &json!({}))]);
    let agent = fake.builder().tools(tools).build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    let answer = fake.answers().remove(0);
    (fake, answer)
}

/// What Claude Code learns about one tool.
async fn described(tool: Tool) -> Value {
    let (_, answer) = answer(vec![tool], to_tools("q-1", "tools/list", &json!({}))).await;
    answer["response"]["mcp_response"]["result"]["tools"][0].clone()
}

fn with_schema(name: &str, schema: Value) -> Tool {
    let run = |arguments: JsonMap, _| {
        let city = arguments
            .get("city")
            .and_then(Value::as_str)
            .unwrap_or("ok")
            .to_owned();
        std::future::ready(format!("Sunny in {city}"))
    };
    Tool::with_schema(name, "Get the weather.", schema, run)
}

#[tokio::test]
async fn test_prepare_tools_creates_mcp_server() {
    let add = tool("add", &["a", "b"], |_| "3".to_owned());
    let (fake, _) = answer(vec![add], to_tools("q-1", "ping", &json!({}))).await;
    let arguments = &fake.commands()[0].arguments;
    assert!(arguments.contains(&"--allowedTools=mcp___agent_framework_tools__add".to_owned()));
}

#[tokio::test]
async fn test_function_tool_to_sdk_mcp_tool() {
    let greet =
        |arguments: JsonMap, _| std::future::ready(format!("Hello, {}!", arguments["name"]));
    let schema = json!({ "type": "object", "properties": { "name": { "type": "string" } } });
    let described = described(Tool::with_schema("greet", "Greet someone.", schema, greet)).await;
    assert_eq!(described["name"], "greet");
    assert_eq!(described["description"], "Greet someone.");
    assert!(described["inputSchema"]["properties"]["name"].is_object());
}

#[tokio::test]
async fn test_function_tool_to_sdk_mcp_tool_preserves_defs_for_nested_types() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Address {
        street: String,
        city: String,
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Person {
        name: String,
        address: Address,
    }
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Arguments {
        person: Person,
    }
    let create = async |Arguments { person }: Arguments| {
        let Address { street, city } = person.address;
        Json(format!("{} lives at {street}, {city}", person.name))
    };
    let described = described(Tool::new("create_person", "Create a person.", create)).await;
    assert!(
        described["inputSchema"]["$defs"]["Address"].is_object(),
        "{described}"
    );
    assert!(described["inputSchema"]["properties"]["person"].is_object());
}

#[tokio::test]
async fn test_function_tool_to_sdk_mcp_tool_uses_json_schema() {
    let schema = json!({
        "type": "object",
        "title": "WeatherInput",
        "properties": {
            "city": { "type": "string", "description": "City name" },
            "unit": { "$ref": "#/$defs/Unit" },
        },
        "required": ["city"],
        "additionalProperties": false,
        "$defs": { "Unit": { "type": "string", "enum": ["celsius", "fahrenheit"] } },
    });
    let weather = with_schema("get_weather", schema.clone());
    assert_eq!(described(weather.clone()).await["inputSchema"], schema);
    let call = calls("q-1", "get_weather", &json!({ "city": "Paris" }));
    let (_, answer) = answer(vec![weather], call).await;
    assert_eq!(result_text(&answer), "Sunny in Paris");
}

#[tokio::test]
async fn test_function_tool_to_sdk_mcp_tool_keeps_input_model_keywords() {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct WeatherInput {
        city: String,
    }
    let weather = async |input: WeatherInput| format!("Sunny in {}", input.city);
    let weather = Tool::new("get_weather", "Get the weather.", weather);
    let schema = Arc::clone(&weather.spec().parameters);
    let described = described(weather).await;
    assert_eq!(described["inputSchema"], *schema);
    assert_eq!(described["inputSchema"]["additionalProperties"], false);
}

#[tokio::test]
async fn test_function_tool_to_sdk_mcp_tool_sets_type_and_properties() {
    let city = json!({ "city": { "type": "string" } });
    for (schema, expected) in [
        (
            json!({ "properties": city }),
            json!({ "type": "object", "properties": city }),
        ),
        (
            json!({ "type": "object", "additionalProperties": false }),
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        ),
        (
            json!({ "type": ["object", "null"], "properties": city }),
            json!({ "type": "object", "properties": city }),
        ),
        (
            json!({ "type": "object", "properties": null }),
            json!({ "type": "object", "properties": {} }),
        ),
        (json!({}), json!({ "type": "object", "properties": {} })),
    ] {
        let lookup = with_schema("lookup", schema.clone());
        let before = Arc::clone(&lookup.spec().parameters);
        assert_eq!(
            described(lookup.clone()).await["inputSchema"],
            expected,
            "{schema}"
        );
        assert_eq!(lookup.spec().parameters, before);
    }
}

#[tokio::test]
async fn test_tool_handler_success() {
    let (_, answer) = answer(
        vec![greet()],
        calls("q-1", "greet", &json!({ "name": "World" })),
    )
    .await;
    assert_eq!(result_text(&answer), "Hello, World!");
}

#[tokio::test]
async fn test_tool_handler_error() {
    let failing = failing_tool("failing_tool", "Something went wrong");
    let (_, answer) = answer(vec![failing], calls("q-1", "failing_tool", &json!({}))).await;
    let text = result_text(&answer);
    assert!(
        text.contains("Error:") && text.contains("Something went wrong"),
        "{text}"
    );
}
