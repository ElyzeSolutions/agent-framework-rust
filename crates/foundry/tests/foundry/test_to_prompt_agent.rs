//! The definition of an agent that is published in a project.

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{
    BoxFuture, ChatOptions, ResponseFormat, Session, Tool, ToolChoice, ToolSource, Values,
};
use agent_framework_foundry::definition::FoundryAgentDefinition;
use agent_framework_foundry::tools::{HostedMcpServer, WebSearch};
use agent_framework_foundry::{FoundryChatClient, to_prompt_agent};
use agent_framework_openai::client::OpenAiChatClient;
use schemars::JsonSchema;
use serde_json::{Value, json};

use crate::foundry::{given, raw_tool};
use crate::requests::{Service, client, map, open};

fn foundry(model: &str) -> FoundryChatClient {
    let builder = FoundryChatClient::builder().model(model);
    builder.project(given(&Service::new())).build().unwrap()
}

/// An agent with a client for `gpt-4o-mini`.
fn agent() -> ChatAgentBuilder {
    ChatAgent::builder(foundry("gpt-4o-mini")).instructions("x")
}

fn definition(agent: ChatAgentBuilder) -> FoundryAgentDefinition {
    to_prompt_agent(&agent.build().unwrap()).unwrap()
}

fn json(agent: ChatAgentBuilder) -> Value {
    definition(agent).to_json().clone().into()
}

/// The text of the error.
fn refused(agent: ChatAgentBuilder) -> String {
    let error = to_prompt_agent(&agent.build().unwrap()).unwrap_err();
    error.message().to_owned()
}

fn get_weather() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"location": {"type": "string", "description": "City name"}},
        "required": ["location"],
    });
    let run = |_: JsonMap, _| std::future::ready("sunny".to_owned());
    let text = "Get the weather for a location.";
    Tool::with_schema("get_weather", text, schema, run)
}

/// Not each field is read: only the schema of the type counts.
#[derive(JsonSchema)]
#[expect(dead_code, reason = "only the schema of the type is used")]
struct WeatherReply {
    location: String,
    condition: String,
}

#[test]
fn test_to_prompt_agent_minimal() {
    let found = definition(agent().instructions("Be helpful."));
    assert_eq!(found.model(), Some("gpt-4o-mini"));
    assert_eq!(found.instructions(), Some("x\nBe helpful."));
    assert_eq!(found.tools().len(), 0);
    assert!(!found.to_json().contains_key("tools"));
}

#[test]
fn test_to_prompt_agent_serializes_cleanly() {
    let expected = json!({"kind": "prompt", "model": "gpt-4o-mini", "instructions": "x"});
    assert_eq!(json(agent()), expected);
}

#[test]
fn test_to_prompt_agent_rejects_non_foundry_client() {
    let text = refused(ChatAgent::builder(client()));
    assert!(text.contains("FoundryChatClient"), "{text}");
}

#[test]
fn test_to_prompt_agent_rejects_missing_model() {
    // The builder of Foundry wants a model, so this client only has the name of the provider.
    let client = OpenAiChatClient::builder()
        .environment(agent_framework_core::Environment::empty())
        .transport(Service::new())
        .provider("azure.ai.foundry")
        .build();
    let text = refused(ChatAgent::builder(client.unwrap()));
    assert!(text.contains("Agent has no model"), "{text}");
}

#[test]
fn test_to_prompt_agent_no_instructions() {
    let agent =
        ChatAgent::builder(foundry("gpt-4o-mini")).tools([Tool::from(WebSearch::default())]);
    let found = definition(agent);
    assert_eq!(found.model(), Some("gpt-4o-mini"));
    assert_eq!(found.instructions(), None);
    assert!(!found.to_json().contains_key("instructions"));
}

#[test]
fn test_to_prompt_agent_prefers_default_options_model() {
    let options = ChatOptions {
        model: Some("agent-override".to_owned()),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(foundry("client-model")).options(&options);
    assert_eq!(definition(agent).model(), Some("agent-override"));
}

#[test]
fn test_to_prompt_agent_falls_back_to_client_model() {
    let agent = ChatAgent::builder(foundry("client-model"));
    assert_eq!(definition(agent).model(), Some("client-model"));
}

/// Rust has one client for a project. Here other parts of the program use it too.
#[test]
fn test_to_prompt_agent_works_with_raw_foundry_chat_client() {
    let client = std::sync::Arc::new(foundry("gpt-4o"));
    let agent = ChatAgent::builder(client);
    assert_eq!(definition(agent).model(), Some("gpt-4o"));
}

#[test]
fn test_to_prompt_agent_does_not_mutate_default_options() {
    let extra = json!({
        "reasoning": {"effort": "low"},
        "response_format": {"type": "json_object"},
        "verbosity": "low",
    });
    let options = ChatOptions {
        temperature: Some(0.3),
        top_p: Some(0.5),
        ..open(extra.clone())
    };
    let agent = agent().options(&options).tools([get_weather()]).build();
    let agent = agent.unwrap();
    let first = to_prompt_agent(&agent).unwrap();
    assert_eq!(Value::from(agent.options().extra.clone()), extra);
    assert_eq!(agent.options().tool_choice, Some(ToolChoice::AUTO));
    assert_eq!(to_prompt_agent(&agent).unwrap(), first);
}

#[test]
fn test_to_prompt_agent_passes_through_sdk_tool_instances() {
    let search = json!({"type": "web_search", "name": "news", "description": "Finds news."});
    let code = json!({"type": "code_interpreter", "container": {"type": "auto"}});
    let tools = [raw_tool(search.clone()), raw_tool(code.clone())];
    assert_eq!(definition(agent().tools(tools)).tools(), [search, code]);
}

#[test]
fn test_to_prompt_agent_converts_function_tool() {
    let found = definition(agent().tools([get_weather()]));
    let expected = json!({
        "type": "function",
        "name": "get_weather",
        "description": "Get the weather for a location.",
        "strict": true,
        "parameters": {
            "type": "object",
            "properties": {"location": {"type": "string", "description": "City name"}},
            "required": ["location"],
            "additionalProperties": false,
        },
    });
    assert_eq!(found.tools(), [expected]);
}

#[test]
fn test_to_prompt_agent_preserves_mixed_tool_order() {
    let tools = [Tool::from(WebSearch::default()), get_weather()];
    let found = definition(agent().tools(tools));
    assert_eq!(found.tools().len(), 2);
    assert_eq!(found.tools()[0]["type"], "web_search");
    assert_eq!(found.tools()[1]["name"], "get_weather");
}

#[test]
fn test_to_prompt_agent_passes_through_hosted_mcp_tool() {
    let server = HostedMcpServer {
        name: "github".to_owned(),
        url: Some("https://mcp.example.com".to_owned()),
        ..HostedMcpServer::default()
    };
    let found = definition(agent().tools([Tool::try_from(server).unwrap()]));
    assert_eq!(found.tools().len(), 1);
    assert_eq!(found.tools()[0]["type"], "mcp");
    assert_eq!(found.tools()[0]["server_label"], "github");
}

#[test]
fn test_to_prompt_agent_rejects_local_mcp_tool() {
    struct LocalServer;

    impl ToolSource for LocalServer {
        fn tools<'a>(
            &'a self,
            _: &'a Values,
            _: Option<&'a Session>,
        ) -> BoxFuture<'a, Result<Vec<Tool>>> {
            Box::pin(async { Ok(Vec::new()) })
        }
    }

    let text = refused(agent().tool_source(LocalServer));
    assert!(text.contains("get_mcp_tool"), "{text}");
}

#[test]
fn test_to_prompt_agent_accepts_dict_tool() {
    let tool = json!({"type": "web_search"});
    let found = definition(agent().options(&open(json!({"tools": [tool]}))));
    assert_eq!(found.tools(), [tool]);
}

#[test]
fn test_to_prompt_agent_accepts_dict_function_tool() {
    let tool = json!({
        "type": "function",
        "name": "lookup",
        "description": "Look up a value.",
        "parameters": {"type": "object", "properties": {}},
    });
    let found = definition(agent().tools([raw_tool(tool.clone())]));
    assert_eq!(found.tools(), [tool]);
}

#[test]
fn test_to_prompt_agent_rejects_dict_tool_without_type() {
    let tool = json!({"name": "missing_type"});
    for agent in [
        agent().tools([raw_tool(tool.clone())]),
        agent().options(&open(json!({"tools": [tool]}))),
        agent().options(&open(json!({"tools": ["web_search"]}))),
    ] {
        let text = refused(agent);
        assert!(text.contains("'type'"), "{text}");
    }
}

#[test]
fn test_to_prompt_agent_temperature_top_p_unset_by_default() {
    let found = json(agent());
    assert_eq!(found.get("temperature"), None);
    assert_eq!(found.get("top_p"), None);
}

fn with_freedom(temperature: f64, top_p: f64) -> Value {
    let options = ChatOptions {
        temperature: Some(temperature),
        top_p: Some(top_p),
        ..ChatOptions::default()
    };
    json(agent().options(&options))
}

#[test]
fn test_to_prompt_agent_lifts_temperature_top_p_from_default_options() {
    let found = with_freedom(0.42, 0.8);
    assert_eq!(found["temperature"], 0.42);
    assert_eq!(found["top_p"], 0.8);
}

#[test]
fn test_to_prompt_agent_temperature_zero_is_honored() {
    let found = with_freedom(0.0, 0.0);
    assert_eq!(found["temperature"], 0.0);
    assert_eq!(found["top_p"], 0.0);
}

fn with_choice(choice: ToolChoice, tools: Vec<Tool>) -> Value {
    let options = ChatOptions {
        tool_choice: Some(choice),
        ..ChatOptions::default()
    };
    let mut found = json(agent().options(&options).tools(tools));
    found["tool_choice"].take()
}

#[test]
fn test_to_prompt_agent_tool_choice_omitted_when_no_tools() {
    assert_eq!(json(agent()).get("tool_choice"), None);
    let choice = with_choice(ToolChoice::REQUIRED, Vec::new());
    assert_eq!(choice, Value::Null);
}

#[test]
fn test_to_prompt_agent_tool_choice_auto_with_tools() {
    assert_eq!(json(agent().tools([get_weather()]))["tool_choice"], "auto");
}

#[test]
fn test_to_prompt_agent_tool_choice_required_string_with_tools() {
    let choice = with_choice(ToolChoice::REQUIRED, vec![get_weather()]);
    assert_eq!(choice, "required");
}

#[test]
fn test_to_prompt_agent_tool_choice_required_function_dict() {
    let choice = with_choice(ToolChoice::function("get_weather"), vec![get_weather()]);
    assert_eq!(choice, json!({"type": "function", "name": "get_weather"}));
}

#[test]
fn test_to_prompt_agent_tool_choice_auto_allowed_tools() {
    let choice = ToolChoice::AUTO.only(["get_weather"]).unwrap();
    let expected = json!({
        "type": "allowed_tools",
        "mode": "auto",
        "tools": [{"type": "function", "name": "get_weather"}],
    });
    assert_eq!(with_choice(choice, vec![get_weather()]), expected);
}

#[test]
fn test_to_prompt_agent_lifts_reasoning_dict_from_default_options() {
    let reasoning = json!({"effort": "high", "summary": "concise"});
    let options = open(json!({ "reasoning": reasoning }));
    assert_eq!(json(agent().options(&options))["reasoning"], reasoning);
}

/// Rust has no type for it: the open option takes any value that serde can write.
#[test]
fn test_to_prompt_agent_lifts_reasoning_model_from_default_options() {
    #[derive(serde::Serialize)]
    struct Reasoning {
        effort: &'static str,
    }

    let reasoning = serde_json::to_value(Reasoning { effort: "medium" }).unwrap();
    let options = open(json!({ "reasoning": reasoning }));
    assert_eq!(
        json(agent().options(&options))["reasoning"],
        json!({"effort": "medium"})
    );
}

#[test]
fn test_to_prompt_agent_lifts_response_format_dict_to_text() {
    let schema = json!({"type": "object", "properties": {"temp": {"type": "number"}}});
    let format = json!({
        "type": "json_schema",
        "json_schema": {"name": "weather", "schema": schema},
    });
    let found = json(agent().options(&open(json!({ "response_format": format }))));
    let expected = json!({"type": "json_schema", "name": "weather", "schema": schema});
    assert_eq!(found["text"], json!({ "format": expected }));
}

fn reply(text: Value) -> ChatOptions {
    ChatOptions {
        response_format: Some(ResponseFormat::of::<WeatherReply>()),
        ..open(text)
    }
}

#[test]
fn test_to_prompt_agent_lifts_response_format_pydantic_to_text() {
    let found = json(agent().options(&reply(json!({}))));
    let format = &found["text"]["format"];
    assert_eq!(format["type"], "json_schema");
    assert_eq!(format["name"], "WeatherReply");
    assert_eq!(format["schema"]["properties"]["location"]["type"], "string");
}

#[test]
fn test_to_prompt_agent_merges_verbosity_into_text() {
    let found = json(agent().options(&open(json!({"verbosity": "low"}))));
    assert_eq!(found["text"], json!({"verbosity": "low"}));
}

#[test]
fn test_to_prompt_agent_raises_on_conflicting_response_format_and_text_format() {
    let options = reply(json!({"text": {"format": {"type": "json_object"}}}));
    let text = refused(agent().options(&options));
    assert!(text.contains("Conflicting response_format"), "{text}");
}

#[test]
fn test_to_prompt_agent_passes_through_text_dict_from_default_options() {
    let text = json!({"format": {"type": "text"}, "verbosity": "high"});
    let found = json(agent().options(&open(json!({ "text": text }))));
    assert_eq!(found["text"], text);
}

#[test]
fn test_to_prompt_agent_kwarg_only_fields_unset_by_default() {
    let found = json(agent());
    assert_eq!(found.get("structured_inputs"), None);
    assert_eq!(found.get("rai_config"), None);
}

#[test]
fn test_to_prompt_agent_forwards_structured_inputs_kwarg() {
    let inputs = json!({"city": {"description": "Target city."}});
    let found = definition(agent()).structured_inputs(map(inputs.clone()));
    assert_eq!(found.to_json()["structured_inputs"], inputs);
}

#[test]
fn test_to_prompt_agent_forwards_rai_config_kwarg() {
    let found = definition(agent()).rai_policy("test-policy");
    let expected = json!({"rai_policy_name": "test-policy"});
    assert_eq!(found.to_json()["rai_config"], expected);
}

#[test]
fn test_to_prompt_agent_combines_all_sources() {
    let options = ChatOptions {
        temperature: Some(0.3),
        top_p: Some(0.95),
        tool_choice: Some(ToolChoice::AUTO),
        max_tokens: Some(100),
        ..open(json!({"reasoning": {"effort": "medium"}, "verbosity": "low"}))
    };
    let found = definition(agent().options(&options).tools([get_weather()]))
        .structured_inputs(map(json!({"q": {"description": "query"}})))
        .rai_policy("test-policy");
    assert_eq!(found.tools().len(), 1);
    let mut found = found.to_json().clone();
    found.remove("tools");
    let expected = json!({
        "kind": "prompt",
        "model": "gpt-4o-mini",
        "instructions": "x",
        "temperature": 0.3,
        "top_p": 0.95,
        "tool_choice": "auto",
        "reasoning": {"effort": "medium"},
        "text": {"verbosity": "low"},
        "structured_inputs": {"q": {"description": "query"}},
        "rai_config": {"rai_policy_name": "test-policy"},
    });
    assert_eq!(Value::from(found), expected);
}
