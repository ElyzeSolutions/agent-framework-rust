use agent_framework_core::{Agent as _, Environment, ResponseFormat};
use agent_framework_declarative::{AllowedValues, ConnectionKind, ToolKind, from_yaml};

use crate::kit::{
    API_KEY, CURRENT_MODELS, EVERYTHING, OPENAI_CHAT, OUTPUT_SCHEMA, REMOTE, SNAKE_CASE, VARIABLES,
    factory, make, read, read_with, tool_of,
};

fn same(left: Option<f64>, right: f64) {
    assert!((left.unwrap() - right).abs() < 1e-9, "{left:?} {right}");
}

#[test]
fn from_yaml_does_not_throw() {
    for yaml in [
        EVERYTHING,
        API_KEY,
        VARIABLES,
        OUTPUT_SCHEMA,
        OPENAI_CHAT,
        CURRENT_MODELS,
        REMOTE,
    ] {
        let allowed = AllowedValues::none().with("Temperature", "0.9");
        let agent = read_with(yaml, &allowed.with("TopP", "0.8"));
        assert_eq!(agent.kind.as_deref(), Some("Prompt"));
    }
}

#[test]
fn from_yaml_rejects_empty_input() {
    assert!(factory().agent_from_yaml("").is_err());
}

#[test]
fn wrap_prompt_agent_with_bot_only_binds_referenced_allowed_configuration_with_values() {
    let yaml = "
kind: Prompt
name: Review
model:
  id: local-test
  options:
    temperature: =Env.Temperature
    topP: =Env.TopP
    topK: =Env.TopK
";
    let environment = Environment::empty()
        .with("Temperature", "0.5")
        .with("TopP", "0.9")
        .with("Unreferenced", "unused");
    let mut names = AllowedValues::names_in(&from_yaml(yaml).unwrap());
    assert!(names.iter().eq(["Temperature", "TopK", "TopP"]));
    names.retain(|name| ["Temperature", "TopK", "Unreferenced"].contains(&name.as_str()));
    let allowed = AllowedValues::none().allow(&environment, names);
    assert!(allowed.names().eq(["Temperature"]));
}

#[test]
fn create_from_yaml_async_preserves_metadata_and_options_after_yaml_round_trip_async() {
    let agent = make(OUTPUT_SCHEMA);
    assert_eq!(agent.info().name.as_deref(), Some("Translation Assistant"));
    let options = agent.options();
    assert_eq!(options.model.as_deref(), Some("gpt-4o"));
    same(options.temperature, 0.9);
    let Some(ResponseFormat::JsonSchema(format)) = &options.response_format else {
        panic!("{:?}", options.response_format);
    };
    let answer = &format.schema["properties"]["answer"];
    assert_eq!(answer["description"], "The answer text.");
}

#[test]
fn from_yaml_properties() {
    let agent = read(EVERYTHING);
    assert_eq!(agent.name.as_deref(), Some("AgentName"));
    assert_eq!(agent.description.as_deref(), Some("Agent description"));
    let instructions = agent.instructions.as_deref();
    assert_eq!(instructions, Some("You are a helpful assistant."));
    assert!(agent.model.is_some());
    assert_eq!(agent.tools.len(), 5);
}

#[test]
fn from_yaml_current_models() {
    for yaml in [CURRENT_MODELS, SNAKE_CASE] {
        let options = make(yaml).options().clone();
        assert_eq!(options.model.as_deref(), Some("gpt-4o"));
        same(options.temperature, 0.7);
        same(options.top_p, 0.9);
        same(options.frequency_penalty, 0.7);
        same(options.presence_penalty, 0.7);
        assert_eq!(options.max_tokens, Some(1024));
        assert_eq!(options.seed, Some(42));
        assert_eq!(options.stop.unwrap(), ["###", "END", "STOP"]);
        assert_eq!(options.allow_multiple_tool_calls, Some(true));
        assert_eq!(options.response_format, Some(ResponseFormat::Text));
    }
}

#[test]
fn from_yaml_output_schema() {
    let schema = read(OUTPUT_SCHEMA).output_schema.unwrap().to_json_schema();
    assert_eq!(schema["properties"]["language"]["type"], "string");
}

#[test]
fn from_yaml_code_interpreter() {
    let tool = tool_of(EVERYTHING, "code_interpreter");
    assert_eq!(tool.name, None);
}

#[test]
fn from_yaml_function_tool() {
    let tool = tool_of(EVERYTHING, "function");
    assert_eq!(tool.name.as_deref(), Some("GetWeather"));
    let description = "Get the weather for a given location.";
    assert_eq!(tool.description.as_deref(), Some(description));
}

#[test]
fn from_yaml_mcp() {
    let ToolKind::Mcp(server) = tool_of(EVERYTHING, "mcp").kind else {
        panic!("no server");
    };
    assert_eq!(server.server_name.as_deref(), Some("PersonInfoTool"));
    let ConnectionKind::Anonymous { endpoint } = server.connection.unwrap().kind else {
        panic!("another connection");
    };
    assert_eq!(endpoint.as_deref(), Some("https://my-mcp-endpoint.com/api"));
}

#[test]
fn from_yaml_web_search_tool() {
    let tool = tool_of(EVERYTHING, "web_search");
    assert_eq!(tool.name.as_deref(), Some("WebSearchTool"));
}

#[test]
fn from_yaml_file_search_tool() {
    let ToolKind::FileSearch(search) = tool_of(EVERYTHING, "file_search").kind else {
        panic!("no search");
    };
    assert_eq!(search.vector_store_ids, ["1", "2", "3"]);
}

#[test]
fn from_yaml_api_key_connection() {
    let connection = read(API_KEY).model.unwrap().connection.unwrap();
    let ConnectionKind::ApiKey { endpoint, key } = connection.kind else {
        panic!("another connection");
    };
    let address = "https://my-azure-openai-endpoint.openai.azure.com/";
    assert_eq!(endpoint.as_deref(), Some(address));
    assert_eq!(key.unwrap().expose(), "my-api-key");
}

#[test]
fn from_yaml_remote_connection() {
    let connection = read(REMOTE).model.unwrap().connection.unwrap();
    let ConnectionKind::Remote { endpoint, .. } = connection.kind else {
        panic!("another connection");
    };
    let address = "https://my-azure-openai-endpoint.openai.azure.com/";
    assert_eq!(endpoint.as_deref(), Some(address));
}

#[test]
fn from_yaml_with_variable_references() {
    let allowed = AllowedValues::none()
        .with("OpenAIEndpoint", "endpoint")
        .with("OpenAIApiKey", "apiKey")
        .with("Temperature", "0.9")
        .with("TopP", "0.8");
    let model = read_with(VARIABLES, &allowed).model.unwrap();
    let options = model.options.unwrap();
    same(options.temperature, 0.9);
    same(options.top_p, 0.8);
    let ConnectionKind::ApiKey { endpoint, key } = model.connection.unwrap().kind else {
        panic!("another connection");
    };
    assert_eq!(endpoint.as_deref(), Some("endpoint"));
    assert_eq!(key.unwrap().expose(), "apiKey");
}
