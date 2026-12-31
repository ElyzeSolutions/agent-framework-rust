use agent_framework_core::{Agent as _, Environment, ResponseFormat, ToolChoice};
use agent_framework_declarative::AllowedValues;

use crate::kit::{TEST_AGENT, VARIABLES, factory, make};

fn same(left: Option<f64>, right: f64) {
    assert!((left.unwrap() - right).abs() < 1e-9, "{left:?} {right}");
}

#[test]
fn try_create_async_with_chat_client_in_constructor_creates_agent_async() {
    let agent = make(TEST_AGENT);
    assert_eq!(agent.info().name.as_deref(), Some("Test Agent"));
    let description = agent.info().description.as_deref();
    assert_eq!(description, Some("Test Description"));
}

#[test]
fn try_create_async_creates_chat_options_async() {
    let agent = make(TEST_AGENT);
    let options = agent.options();
    let instructions = options.instructions.clone();
    assert_eq!(instructions, Some("You are a helpful assistant.".into()));
    same(options.temperature, 0.7);
    same(options.frequency_penalty, 0.7);
    same(options.presence_penalty, 0.7);
    same(options.top_p, 0.9);
    assert_eq!(options.max_tokens, Some(1024));
    assert_eq!(options.seed, Some(42));
    assert_eq!(options.model.as_deref(), Some("gpt-4o"));
    let stop = options.stop.as_deref().unwrap();
    assert_eq!(stop, ["###", "END", "STOP"]);
    assert_eq!(options.allow_multiple_tool_calls, Some(true));
    assert_eq!(options.tool_choice, Some(ToolChoice::AUTO));
    assert_eq!(options.extra["customProperty"], "customValue");
    // The schema of the answer wins against the option `text`.
    let format = options.response_format.as_ref();
    assert!(matches!(format, Some(ResponseFormat::JsonSchema(_))));
}

#[test]
fn get_chat_options_async_maps_tool_mode_without_leaking_it_into_additional_properties_async() {
    let cases = [
        ("none", ToolChoice::NONE),
        ("require_any", ToolChoice::REQUIRED),
        ("Lookup", ToolChoice::function("Lookup")),
    ];
    for (mode, expected) in cases {
        let yaml = format!(
            "kind: Prompt\nname: Review\nmodel:\n  id: local-test\n  options:\n    chatToolMode: {mode}\n"
        );
        let agent = make(&yaml);
        assert_eq!(agent.options().tool_choice, Some(expected), "{mode}");
        assert_eq!(agent.options().extra.len(), 0);
    }
}

#[test]
fn try_create_async_creates_tools_async() {
    let agent = make(TEST_AGENT);
    let tools = agent.options().tools.iter();
    let kinds: Vec<_> = tools.map(|tool| tool.name().to_owned()).collect();
    assert_eq!(kinds.len(), 5, "{kinds:?}");
}

#[test]
fn try_create_async_with_options_loads_allowed_configuration_async() {
    let environment = Environment::empty()
        .with("Temperature", "0.9")
        .with("TopP", "0.8")
        .with("OpenAIEndpoint", "https://example.openai.azure.com/")
        .with("OpenAIApiKey", "test-key");
    let names = ["Temperature", "TopP", "OpenAIEndpoint", "OpenAIApiKey"];
    let allowed = AllowedValues::none().allow(&environment, names);
    let agent = factory().allowed_values(allowed).agent_from_yaml(VARIABLES);
    let agent = agent.unwrap();
    same(agent.options().temperature, 0.9);
    same(agent.options().top_p, 0.8);
}

#[test]
fn try_create_async_with_legacy_configuration_throws_async() {
    let error = factory().agent_from_yaml(VARIABLES).unwrap_err();
    assert!(error.to_string().contains("temperature"), "{error}");
}

#[test]
fn try_create_async_only_loads_allowed_referenced_configuration_async() {
    let environment = Environment::empty()
        .with("Temperature", "0.9")
        .with("TopP", "0.8");
    let allowed = AllowedValues::none().allow(&environment, ["Temperature"]);
    let error = factory().allowed_values(allowed).agent_from_yaml(VARIABLES);
    let error = error.unwrap_err().to_string();
    assert!(error.contains("topP"), "{error}");
}
