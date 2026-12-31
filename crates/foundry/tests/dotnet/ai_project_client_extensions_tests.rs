//! `AIProjectClientExtensionsTests.cs`: agents that are made from a project.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Agent as _, AgentExt as _, ChatClient as _, Tool};
use agent_framework_foundry::definition::{AgentNotes, AgentVersion, FoundryAgentDefinition};
use agent_framework_foundry::tools::{
    A2aAgent, AzureAiSearch, BingCustomSearch, BingGrounding, OpenApi, StructuredOutput,
    browser_automation, fabric, sharepoint,
};
use agent_framework_foundry::{FoundryAgent, FoundryAgentClient, FoundryChatClient};
use agent_framework_testkit::tool;
use http::StatusCode;
use serde_json::{Value, json};

use crate::agents::{Script, answered, builder};
use crate::foundry::{given, own};
use crate::requests::{Service, map, run};

fn agent(service: &Service) -> ChatAgent {
    let client = FoundryChatClient::builder().model("gpt-4o-mini");
    let client = client.project(own(service).build().unwrap());
    let agent = ChatAgent::builder(client.build().unwrap()).instructions("Be brief.");
    agent.build().unwrap()
}

#[test]
fn as_ai_agent_rapi_with_model_and_instructions_stamps_agent_framework_user_agent_segment_async() {
    let service = Service::new();
    run(async { agent(&service).run("Hello").await }).unwrap();
    let request = service.request();
    let user_agent = request.headers["user-agent"].to_str().unwrap();
    let own = format!("agent-framework-rust/{}", env!("CARGO_PKG_VERSION"));
    assert!(user_agent.starts_with(&own), "{user_agent}");
}

#[test]
fn as_ai_agent_rapi_with_model_and_instructions_exposes_foundry_chat_client_and_provider_name() {
    let agent = agent(&Service::new());
    let info = agent.client().info();
    assert_eq!(info.provider, "azure.ai.foundry");
    assert_eq!(info.model.as_deref(), Some("gpt-4o-mini"));
}

fn error_for(name: &str) -> String {
    let client = builder().project(given(&Service::new())).agent_name(name);
    client.build().unwrap_err().message().to_owned()
}

#[test]
fn as_ai_agent_with_agent_reference_with_invalid_agent_name_throws_argument_exception() {
    let long = "a".repeat(64);
    let long = long.as_str();
    for name in [
        "-start",
        "end-",
        "with space",
        "a/b",
        "..",
        "a?b",
        "a.b",
        "a_b",
        "é",
        long,
    ] {
        let error = error_for(name);
        assert!(error.contains("name"), "{name}: {error}");
    }
}

#[test]
fn as_ai_agent_by_name_with_empty_name_throws_argument_exception() {
    let error = error_for("");
    assert!(error.contains("Agent name is required"), "{error}");
}

/// The version 7 of an agent with these tools in its definition.
fn version_json(tools: &Value) -> Value {
    let definition = json!({
        "kind": "prompt",
        "model": "gpt-4-turbo",
        "instructions": "Test instructions",
        "tools": tools,
    });
    json!({"name": "agent-abc123", "version": "7", "definition": definition})
}

/// Reads this version from a project.
fn version_with(tools: Value) -> AgentVersion {
    let service = Service::with(StatusCode::OK, &version_json(&tools));
    run(given(&service).agent_version("agent-abc123", Some("7"))).unwrap()
}

fn client_for(version: AgentVersion, service: &Script) -> FoundryAgentClient {
    let client = builder().project(service.project()).published(version);
    client.build().unwrap()
}

/// An agent of this version for which the program has these functions.
fn agent_with(version: AgentVersion, service: &Script, names: &[&str]) -> Result<FoundryAgent> {
    let tools: Vec<_> = names.iter().map(|name| own_tool(name)).collect();
    client_for(version, service).as_agent(|agent| agent.tools(tools))
}

fn own_tool(name: &str) -> Tool {
    tool(name, &[], |_| "test".to_owned())
}

fn declared(name: &str) -> Value {
    json!({"type": "function", "name": name, "parameters": {}, "strict": false})
}

fn is_agent_7(version: AgentVersion) {
    let service = Script::new([answered("Hi", json!({}))]);
    let agent = agent_with(version, &service, &[]).unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("agent-abc123"));
    run(async { agent.run("Hello").await }).unwrap();
    let expected = json!({"name": "agent-abc123", "version": "7", "type": "agent_reference"});
    assert_eq!(service.bodies()[0]["agent_reference"], expected);
    // The client knows the definition, so it asks nobody for it.
    let definition = run(agent.client().definition()).unwrap();
    assert_eq!(definition.instructions(), Some("Test instructions"));
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn as_ai_agent_with_agent_record_creates_valid_agent() {
    let record = json!({"versions": {"latest": version_json(&json!([]))}});
    let service = Service::with(StatusCode::OK, &record);
    is_agent_7(run(given(&service).agent_version("agent-abc123", None)).unwrap());
}

#[test]
fn as_ai_agent_with_agent_version_creates_valid_agent() {
    is_agent_7(version_with(json!([])));
}

#[test]
fn as_ai_agent_with_agent_record_and_additional_tools_when_definition_has_no_tools_should_not_throw()
 {
    let agent = agent_with(
        version_with(json!([])),
        &Script::new([]),
        &["test_function"],
    );
    let agent = agent.unwrap();
    let definition = agent.client().known_definition().unwrap();
    assert_eq!(definition.tools().len(), 0);
}

#[test]
fn as_ai_agent_additional_ai_tools_when_not_in_the_definition_are_ignored() {
    let service = Script::new([answered("Hi", json!({}))]);
    let version = version_with(json!([declared("inline_tool")]));
    let agent = agent_with(version, &service, &["inline_tool", "additional_tool"]);
    run(async { agent.unwrap().run("Hello").await }).unwrap();
    // The definition alone says which tools the model has.
    assert_eq!(service.bodies()[0].get("tools"), None);
}

#[test]
fn create_ai_agent_async_with_response_tools_in_definition_creates_agent_successfully_async() {
    let schema: JsonMap = map(json!({"type": "object", "properties": {"id": {"type": "string"}}}));
    let spec =
        map(json!({"openapi": "3.0.0", "info": {"title": "T", "version": "1"}, "paths": {}}));
    let tools = [
        own_tool("create_tool"),
        BingCustomSearch {
            connection_id: "connection-id".to_owned(),
            instance_name: "instance-name".to_owned(),
            ..BingCustomSearch::default()
        }
        .into(),
        browser_automation("id"),
        A2aAgent {
            base_url: Some("https://test-uri.example.com".to_owned()),
            ..A2aAgent::default()
        }
        .into(),
        BingGrounding {
            connection_id: "connection-id".to_owned(),
            ..BingGrounding::default()
        }
        .into(),
        fabric("connection-id"),
        OpenApi {
            name: "name".to_owned(),
            spec: spec.clone(),
            ..OpenApi::default()
        }
        .into(),
        sharepoint("connection-id"),
        StructuredOutput {
            name: "name".to_owned(),
            description: "description".to_owned(),
            schema: schema.clone(),
            ..StructuredOutput::default()
        }
        .into(),
        AzureAiSearch {
            connection_id: "connection-id".to_owned(),
            index_name: "name".to_owned(),
            ..AzureAiSearch::default()
        }
        .into(),
    ];
    let client = FoundryChatClient::builder().model("test-model");
    let client = client.project(given(&Service::new())).build().unwrap();
    let agent = ChatAgent::builder(client).tools(tools).build().unwrap();
    let definition = agent_framework_foundry::to_prompt_agent(&agent).unwrap();
    assert_eq!(definition.tools().len(), 10);
    let api = json!({"name": "name", "spec": spec, "auth": {"type": "anonymous"}});
    assert_eq!(
        definition.tools()[6],
        json!({"type": "openapi", "openapi": api})
    );
    let output = json!({
        "name": "name",
        "description": "description",
        "schema": schema,
        "strict": false,
    });
    let expected = json!({"type": "capture_structured_outputs", "outputs": output});
    assert_eq!(definition.tools()[8], expected);

    let version = publish(definition.clone());
    assert_eq!(version.definition, definition);
    agent_with(version, &Script::new([]), &[]).unwrap();
}

/// Publishes a definition at a project that gives it back.
fn publish(definition: FoundryAgentDefinition) -> AgentVersion {
    let answer = json!({"name": "test-agent", "version": "1", "definition": definition.to_json()});
    let service = Service::with(StatusCode::OK, &answer);
    let notes = AgentNotes::default();
    let version = run(given(&service).publish_agent("test-agent", &definition, &notes));
    assert_eq!(service.body()["definition"], json!(definition.to_json()));
    version.unwrap()
}

#[test]
fn as_ai_agent_with_function_tools_in_definition_accepts_declarative_function_async() {
    let version = version_with(json!([declared("get_user_name")]));
    agent_with(version, &Script::new([]), &[]).unwrap();
}

#[test]
fn as_ai_agent_with_partial_tool_set_reports_all_missing_functions_async() {
    let functions = ["lookup", "reserve", "cancel"].map(declared);
    let version = version_with(json!(functions));
    let error = agent_with(version, &Script::new([]), &["lookup"]).unwrap_err();
    let text = error.message();
    assert!(
        text.ends_with("not provided: Function tool: reserve, Function tool: cancel"),
        "{text}"
    );
}

#[test]
fn chat_client_metadata_with_declarative_agent_definition_sets_default_model_id_from_model() {
    let service = Script::new([answered("Hi", json!({}))]);
    let client = client_for(version_with(json!([])), &service);
    assert_eq!(client.info().model.as_deref(), Some("gpt-4-turbo"));
    let agent = client.as_agent(|agent| agent).unwrap();
    run(async { agent.run("Hello").await }).unwrap();
    // Only the service may use it.
    assert_eq!(service.bodies()[0].get("model"), None);
}

#[test]
fn as_ai_agent_with_server_hosted_tools_adds_tools_to_agent_options() {
    // The service runs the search, so nobody misses a function.
    let version = version_with(json!([{"type": "web_search"}]));
    agent_with(version, &Script::new([]), &["other"]).unwrap();
}

/// An agent at its own address, with these functions.
fn at_endpoint(service: &Script, names: &[&str]) -> FoundryAgent {
    let address = "https://test.services.ai.azure.com/api/projects/test-project/agents/it-happy-path/endpoint/protocols/openai";
    let client = builder().project(service.project()).agent_endpoint(address);
    let tools: Vec<_> = names.iter().map(|name| own_tool(name)).collect();
    let client = client.build().unwrap();
    client.as_agent(|agent| agent.tools(tools)).unwrap()
}

#[test]
fn as_ai_agent_with_agent_endpoint_populates_name_and_id_from_slug_and_reuses_project_client() {
    let service = Script::new([answered("Hi", json!({}))]);
    let agent = at_endpoint(&service, &[]);
    assert_eq!(agent.info().name.as_deref(), Some("it-happy-path"));
    run(async { agent.run("Hello").await }).unwrap();
    let path = "agents/it-happy-path/endpoint/protocols/openai/responses?api-version=v1";
    assert_eq!(service.requests()[0].path, path);
}

#[test]
fn as_ai_agent_with_agent_endpoint_forwards_tools_to_inner_chat_options() {
    let agent = at_endpoint(&Script::new([]), &["tool_1", "tool_2"]);
    let tools = agent.tools();
    let names: Vec<_> = tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["tool_1", "tool_2"]);
}
