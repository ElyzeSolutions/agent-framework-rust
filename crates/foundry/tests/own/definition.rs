//! Definitions of agents with odd values, and how a program publishes them.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Instructions, Tool, ToolGroup};
use agent_framework_foundry::definition::{AgentNotes, FoundryAgentDefinition};
use agent_framework_foundry::to_prompt_agent;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::foundry::{client, given};
use crate::requests::{Service, map, run};

fn definition(tools: Vec<Tool>) -> FoundryAgentDefinition {
    let agent = ChatAgent::builder(client()).tools(tools).build();
    to_prompt_agent(&agent.unwrap()).unwrap()
}

fn declared(name: &str, schema: &Value) -> Tool {
    Tool::declaration(name, "", schema.clone())
}

/// Python promises for each function that the service can follow its schema exactly. The service refuses such an agent when it runs.
#[test]
fn a_function_is_strict_only_when_the_service_can_follow_its_schema() {
    let optional = json!({
        "type": "object",
        "properties": {"city": {"type": "string"}, "days": {"type": "integer"}},
        "required": ["city"],
    });
    let open = json!({
        "type": "object",
        "properties": {"labels": {"type": "object", "additionalProperties": {"type": "string"}}},
        "required": ["labels"],
    });
    for schema in [optional, open] {
        let found = definition(vec![declared("one", &schema)]);
        let tool = &found.tools()[0];
        assert_eq!(tool["strict"], false);
        assert_eq!(tool["parameters"]["properties"], schema["properties"]);
        assert_eq!(tool["parameters"]["required"], schema["required"]);
    }
    let none = definition(vec![declared("one", &json!({"type": "object"}))]);
    assert_eq!(none.tools()[0]["strict"], true);
}

#[test]
fn hidden_tools_and_groups_stay_what_they_are() {
    let schema = json!({"type": "object", "properties": {}});
    let tools = vec![
        declared("one", &schema).with_group(ToolGroup::new("crm", "Customers")),
        declared("two", &schema).deferred(),
    ];
    let found = definition(tools);
    let kinds: Vec<_> = found.tools().iter().map(|tool| &tool["type"]).collect();
    assert_eq!(kinds, ["namespace", "function", "tool_search"]);
    assert_eq!(found.tools()[0]["tools"][0]["strict"], true);
    assert_eq!(found.tools()[1]["defer_loading"], true);
}

#[test]
fn parts_of_instructions_become_one_text() {
    let parts = |parts: Vec<Value>| {
        let options = ChatOptions {
            instructions: Some(Instructions::Parts(parts)),
            ..ChatOptions::default()
        };
        let agent = ChatAgent::builder(client()).options(&options).build();
        to_prompt_agent(&agent.unwrap())
    };
    let marked = json!({"type": "input_text", "text": "two", "cache": true});
    let found = parts(vec!["one".into(), marked]).unwrap();
    assert_eq!(found.instructions(), Some("one\ntwo"));
    let error = parts(vec![json!({"type": "input_image"})]).unwrap_err();
    assert!(error.message().contains("without a text"), "{error}");
}

#[test]
fn a_definition_does_not_show_its_instructions() {
    let agent = ChatAgent::builder(client()).instructions("the secret plan");
    let found = to_prompt_agent(&agent.build().unwrap()).unwrap();
    let text = format!("{found:?}");
    assert!(text.contains("test-model") && text.contains("instructions"));
    assert!(!text.contains("secret"), "{text}");
}

fn version() -> Value {
    json!({"name": "guide", "version": "3", "definition": {"kind": "prompt", "model": "m"}})
}

#[test]
fn a_program_publishes_a_version() {
    let service = Service::with(StatusCode::OK, &version());
    let definition = definition(Vec::new());
    let notes = AgentNotes {
        description: Some("Knows the way.".to_owned()),
        metadata: [("team".to_owned(), "travel".to_owned())].into(),
    };
    let project = given(&service);
    let made = run(project.publish_agent("guide", &definition, &notes)).unwrap();
    assert_eq!((&*made.name, &*made.version), ("guide", "3"));
    let request = service.request();
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.path, "agents/guide/versions?api-version=v1");
    let expected = json!({
        "definition": {"kind": "prompt", "model": "test-model"},
        "description": "Knows the way.",
        "metadata": {"team": "travel"},
    });
    assert_eq!(service.body(), expected);
}

#[test]
fn a_name_or_a_version_cannot_leave_its_place_in_the_address() {
    let service = Service::with(StatusCode::OK, &version());
    let project = given(&service);
    let definition = definition(Vec::new());
    for name in ["", "a/b", "../x", "a?b", "-a", &"a".repeat(64)] {
        let error = run(project.agent_version(name, None)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let made = run(project.publish_agent(name, &definition, &AgentNotes::default()));
        assert_eq!(made.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(service.requests().len(), 0);
    run(project.agent_version("guide", Some("../../x?y"))).unwrap();
    let path = "agents/guide/versions/..%2F..%2Fx%3Fy?api-version=v1";
    assert_eq!(service.request().path, path);
}

#[test]
fn an_answer_without_a_definition_is_an_error() {
    let mut no_kind = version();
    no_kind["definition"] = json!({"model": "m"});
    for answer in [
        json!({}),
        json!([]),
        json!({"name": "guide", "version": "3"}),
    ] {
        let project = given(&Service::with(StatusCode::OK, &answer));
        for version in [None, Some("3")] {
            let error = run(project.agent_version("guide", version)).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        }
    }
    let project = given(&Service::with(StatusCode::OK, &no_kind));
    assert!(run(project.agent_version("guide", Some("3"))).is_err());
    assert!(FoundryAgentDefinition::from_json(map(json!({"kind": ""}))).is_err());
}
