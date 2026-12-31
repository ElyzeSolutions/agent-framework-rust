use agent_framework_core::types::{ChatResponse, Message};
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
use agent_framework_gemini::tools::{
    FileSearch, HostedMcpServer, MapsGrounding, WebSearch, code_execution,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::service::{
    Answer, Service, answer, body, builder, client_of, dummy_tool, hello, map, read, run, send,
    types, whole, with_tools,
};

fn tools(tools: Vec<Tool>) -> Vec<Value> {
    body(with_tools(tools))["tools"].as_array().unwrap().clone()
}

/// One tool as the service gets it.
fn one(tool: impl Into<Tool>) -> Value {
    let [tool] = <[_; 1]>::try_from(tools(vec![tool.into()])).unwrap();
    tool
}

#[derive(Deserialize, schemars::JsonSchema)]
struct City {
    city: String,
}

fn weather() -> Tool {
    let run = |place: City| async move { format!("Sunny in {}", place.city) };
    Tool::new("get_weather", "Get the weather for a city.", run)
}

#[test]
fn test_function_call_in_response_mapped_to_content() {
    let call = json!({"id": "call-1", "name": "get_weather", "args": {"city": "Berlin"}});
    let contents = read(json!([{"functionCall": call}]));
    let call = contents[0].as_function_call().unwrap();
    assert_eq!(
        (call.call_id.as_str(), call.name.as_str()),
        ("call-1", "get_weather")
    );
    assert_eq!(call.arguments_map(), map(json!({"city": "Berlin"})));
}

#[test]
fn test_function_call_missing_id_gets_fallback() {
    let contents = read(json!([{"functionCall": {"name": "search", "args": {"q": "test"}}}]));
    assert_ne!(contents[0].as_function_call().unwrap().call_id, "");
}

#[test]
fn test_function_tool_converted_to_function_declaration() {
    let function = &one(weather())["functionDeclarations"][0];
    assert_eq!(function["name"], "get_weather");
    assert_eq!(function["description"], "Get the weather for a city.");
}

#[test]
fn test_function_tool_json_schema_forwarded_to_parameters_json_schema() {
    let schema = json!({
        "type": "object",
        "$defs": {"Item": {"type": "object", "properties": {"title": {"type": "string"}}}},
        "properties": {"items": {"type": "array", "items": {"$ref": "#/$defs/Item"}}},
        "required": ["items"],
    });
    let tool = Tool::declaration("add_items", "Add items.", schema.clone());
    let function = &one(tool)["functionDeclarations"][0];
    assert_eq!(function["parameters"], Value::Null);
    assert_eq!(function["parametersJsonSchema"], schema);
}

/// In Rust a closure becomes a tool with `Tool::new`, which makes the schema of its arguments.
#[test]
fn test_callable_tool_resolved_via_validate_options() {
    let schema = &one(weather())["functionDeclarations"][0]["parametersJsonSchema"];
    assert_eq!(schema["properties"]["city"]["type"], "string");
}

fn mixed(choice: Option<ToolChoice>) -> ChatOptions {
    ChatOptions {
        tool_choice: choice,
        ..with_tools(vec![WebSearch::default().into(), dummy_tool()])
    }
}

#[test]
fn test_developer_api_mixed_native_and_function_tools_enable_server_side_invocations() {
    let config = &body(mixed(None))["toolConfig"];
    assert_eq!(*config, json!({"includeServerSideToolInvocations": true}));
}

#[test]
fn test_developer_api_mixed_native_and_function_tools_preserve_tool_choice() {
    let config = &body(mixed(Some(ToolChoice::AUTO)))["toolConfig"];
    let expected = json!({
        "functionCallingConfig": {"mode": "AUTO"},
        "includeServerSideToolInvocations": true,
    });
    assert_eq!(*config, expected);
}

#[test]
fn test_vertex_ai_mixed_native_and_function_tools_do_not_enable_server_side_invocations() {
    let service = Service::whole(answer(json!([{"text": "Done"}])));
    let client = builder()
        .model("m")
        .vertex_transport(service.clone())
        .build()
        .unwrap();
    send(&client, whole(mixed(Some(ToolChoice::AUTO)))).unwrap();
    let expected = json!({"functionCallingConfig": {"mode": "AUTO"}});
    assert_eq!(service.bodies()[0]["toolConfig"], expected);
}

/// How Gemini may call functions.
fn calling(choice: ToolChoice) -> Value {
    let options = ChatOptions {
        tool_choice: Some(choice),
        ..with_tools(vec![dummy_tool()])
    };
    body(options)["toolConfig"]["functionCallingConfig"].clone()
}

#[test]
fn test_tool_choice_auto_maps_to_auto() {
    assert_eq!(calling(ToolChoice::AUTO), json!({"mode": "AUTO"}));
}

#[test]
fn test_tool_choice_none_maps_to_none() {
    assert_eq!(calling(ToolChoice::NONE), json!({"mode": "NONE"}));
}

#[test]
fn test_tool_choice_required_maps_to_any() {
    assert_eq!(calling(ToolChoice::REQUIRED), json!({"mode": "ANY"}));
}

#[test]
fn test_tool_choice_required_with_name_sets_allowed_function_names() {
    let expected = json!({"mode": "ANY", "allowedFunctionNames": ["dummy"]});
    assert_eq!(calling(ToolChoice::function("dummy")), expected);
}

#[test]
fn test_tool_choice_auto_with_allowed_tools_uses_validated() {
    let expected = json!({"mode": "VALIDATED", "allowedFunctionNames": ["dummy", "other"]});
    assert_eq!(
        calling(ToolChoice::AUTO.only(["dummy", "other"]).unwrap()),
        expected
    );
}

#[test]
fn test_tool_choice_auto_with_empty_allowed_tools_uses_validated() {
    // An empty list is the same as no list for Google, so the model could call all functions. Python sends it.
    let nothing = ToolChoice::AUTO.only([""; 0]).unwrap();
    assert_eq!(calling(nothing), json!({"mode": "NONE"}));
}

#[test]
fn test_tool_choice_required_with_allowed_tools_uses_any() {
    let expected = json!({"mode": "ANY", "allowedFunctionNames": ["dummy"]});
    assert_eq!(
        calling(ToolChoice::REQUIRED.only(["dummy"]).unwrap()),
        expected
    );
}

#[test]
fn test_tool_choice_required_function_name_takes_precedence_over_allowed_tools() {
    let expected = json!({"mode": "ANY", "allowedFunctionNames": ["dummy"]});
    let both = ToolChoice::function("dummy").only(["other", "dummy"]);
    assert_eq!(calling(both.unwrap()), expected);
}

#[test]
fn test_get_web_search_tool_returns_google_search_tool() {
    assert_eq!(one(WebSearch::default()), json!({"googleSearch": {}}));
}

#[test]
fn test_get_web_search_tool_with_params() {
    let (start, end) = ("2024-01-01T00:00:00Z", "2024-12-31T00:00:00Z");
    let tool = WebSearch {
        pages: true,
        blocking_confidence: Some("BLOCK_LOW_AND_ABOVE".into()),
        exclude_domains: vec!["example.com".into()],
        time_range: Some((start.into(), end.into())),
        ..WebSearch::default()
    };
    let expected = json!({"googleSearch": {
        "searchTypes": {"webSearch": {}},
        "blockingConfidence": "BLOCK_LOW_AND_ABOVE",
        "excludeDomains": ["example.com"],
        "timeRangeFilter": {"startTime": start, "endTime": end},
    }});
    assert_eq!(one(tool), expected);
}

#[test]
fn test_get_code_interpreter_tool_returns_code_execution_tool() {
    assert_eq!(one(code_execution()), json!({"codeExecution": {}}));
}

#[test]
fn test_get_maps_grounding_tool_returns_google_maps_tool() {
    assert_eq!(one(MapsGrounding::default()), json!({"googleMaps": {}}));
}

#[test]
fn test_get_maps_grounding_tool_with_params() {
    let auth = json!({"apiKey": "test-key"});
    let tool = MapsGrounding {
        enable_widget: Some(true),
        auth_config: Some(map(auth.clone())),
    };
    assert_eq!(
        one(tool),
        json!({"googleMaps": {"enableWidget": true, "authConfig": auth}})
    );
}

fn stores() -> FileSearch {
    FileSearch {
        store_names: vec!["stores/my-store".into()],
        ..FileSearch::default()
    }
}

#[test]
fn test_get_file_search_tool_returns_file_search_tool() {
    let expected = json!({"fileSearch": {"fileSearchStoreNames": ["stores/my-store"]}});
    assert_eq!(one(stores()), expected);
}

#[test]
fn test_get_file_search_tool_with_params() {
    let tool = one(FileSearch {
        top_k: Some(5),
        metadata_filter: Some("type='pdf'".into()),
        ..stores()
    });
    assert_eq!(tool["fileSearch"]["topK"], 5);
    assert_eq!(tool["fileSearch"]["metadataFilter"], "type='pdf'");
}

const MCP: &str = "https://mcp.example.com/sse";

#[test]
fn test_get_mcp_tool_returns_mcp_server_tool() {
    let tool = HostedMcpServer {
        name: Some("my-mcp".into()),
        ..HostedMcpServer::new(MCP)
    };
    let server = json!({"name": "my-mcp", "streamableHttpTransport": {"url": MCP}});
    assert_eq!(one(tool), json!({"mcpServers": [server]}));
}

#[test]
fn test_get_mcp_tool_forwards_transport_kwargs() {
    let tool = HostedMcpServer {
        headers: vec![("Authorization".into(), "Bearer token".into())],
        timeout: Some(std::time::Duration::from_millis(1500)),
        ..HostedMcpServer::new(MCP)
    };
    assert!(!format!("{tool:?}").contains("Bearer token"));
    let transport = &one(tool)["mcpServers"][0]["streamableHttpTransport"];
    assert_eq!(
        transport["headers"],
        json!({"Authorization": "Bearer token"})
    );
    assert_eq!(transport["timeout"], "1.5s");
}

#[test]
fn test_types_tool_passed_in_tools_list_is_forwarded() {
    let own = Tool::service(map(json!({"googleSearch": {}})));
    assert_eq!(tools(vec![own]), [json!({"googleSearch": {}})]);
}

#[test]
fn test_streaming_answer_after_tool_call_stays_in_history() {
    let call = json!({"id": "call-1", "name": "get_weather", "args": {"city": "Paris"}});
    let events = |parts: Value| Answer::Events(vec![answer(parts)], None);
    let service = Service::new([
        events(json!([{"functionCall": call}])),
        events(json!([{"text": "It is sunny in Paris."}])),
        events(json!([{"text": "Paris."}])),
    ]);
    let client = client_of(&service);
    let question = Message::user("What's the weather in Paris?");
    let tool_loop = ToolLoop::new(client.clone(), LoopConfig::default()).unwrap();
    let request = LoopRequest::new(vec![question.clone()], with_tools(vec![weather()]));
    let end: ChatResponse = run(async { tool_loop.run(request).finish().await.unwrap().response });
    let roles: Vec<_> = end
        .messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    assert_eq!(roles, ["assistant", "tool", "assistant"]);
    assert_eq!(types(&end.messages[1].contents), ["function_result"]);
    assert_eq!(end.messages[2].text(), "It is sunny in Paris.");

    let mut messages = vec![question];
    messages.extend(end.messages);
    messages.push(Message::user("Which city did I ask about?"));
    let mut request = hello(ChatOptions::default());
    request.messages = messages.into();
    send(&client, request).unwrap();
    let body = &service.bodies()[2];
    let contents = body["contents"].as_array().unwrap();
    let roles: Vec<_> = contents
        .iter()
        .map(|content| content["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "model", "user", "model", "user"]);
    assert_eq!(contents[3]["parts"][0]["text"], "It is sunny in Paris.");
}
