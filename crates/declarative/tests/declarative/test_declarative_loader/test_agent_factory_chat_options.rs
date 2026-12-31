use agent_framework_core::{ChatOptions, ToolChoice};
use agent_framework_declarative::{
    AgentDefinition, AgentFactory, ModelDefinition, ModelOptions, Record, Value,
};
use agent_framework_testkit::FakeClient;
use serde_json::json;

use crate::support::text;

fn chat_options(options: Option<ModelOptions>) -> ChatOptions {
    let model = ModelDefinition {
        options,
        ..ModelDefinition::default()
    };
    let definition = AgentDefinition {
        kind: text("Prompt"),
        model: Some(model),
        ..AgentDefinition::default()
    };
    let factory = AgentFactory::new().client(FakeClient::default());
    factory.agent(&definition).unwrap().options().clone()
}

#[test]
fn test_parse_chat_options_with_all_fields() {
    let options = chat_options(Some(ModelOptions {
        temperature: Some(0.7),
        max_output_tokens: Some(1000),
        top_p: Some(0.9),
        frequency_penalty: Some(0.5),
        presence_penalty: Some(0.3),
        seed: Some(42),
        stop_sequences: vec!["STOP".to_owned(), "END".to_owned()],
        allow_multiple_tool_calls: Some(true),
        additional: Record::new().with("chatToolMode", "none"),
        ..ModelOptions::default()
    }));
    assert_eq!(options.temperature, Some(0.7));
    assert_eq!(options.max_tokens, Some(1000));
    assert_eq!(options.top_p, Some(0.9));
    assert_eq!(options.frequency_penalty, Some(0.5));
    assert_eq!(options.presence_penalty, Some(0.3));
    assert_eq!(options.seed, Some(42));
    assert_eq!(options.stop.unwrap(), ["STOP", "END"]);
    assert_eq!(options.allow_multiple_tool_calls, Some(true));
    assert_eq!(options.tool_choice, Some(ToolChoice::NONE));
    assert!(options.extra.is_empty());
}

#[test]
fn test_parse_chat_options_empty_model() {
    let options = chat_options(None);
    assert_eq!((options.temperature, options.max_tokens), (None, None));
    assert!(options.extra.is_empty() && options.tools.is_empty());
}

#[test]
fn test_parse_chat_options_with_additional_properties() {
    let options = chat_options(Some(ModelOptions {
        temperature: Some(0.5),
        additional: Record::new()
            .with("customOption", "customValue")
            .with("temperature", Value::from(json!(0.9))),
        ..ModelOptions::default()
    }));
    let extra = serde_json::Value::Object(options.extra);
    assert_eq!(extra, json!({"customOption": "customValue"}));
    assert_eq!(options.temperature, Some(0.5));
}
