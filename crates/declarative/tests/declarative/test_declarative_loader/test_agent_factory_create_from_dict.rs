use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::{FreshProcess, feature_token, features};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent as _, AgentExt as _, ResponseFormat, Settings, ToolChoice};
use agent_framework_declarative::{AgentFactory, Value};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_testkit::{FakeClient, FakeTransport, HttpReply, in_time};
use serde_json::{Value as Json, json};

fn factory() -> AgentFactory {
    AgentFactory::new().client(FakeClient::default())
}

fn make(definition: Json) -> ChatAgent {
    factory().agent_from_value(&definition.into()).unwrap()
}

#[test]
fn test_create_agent_from_dict_parses_prompt_agent() {
    let agent = make(json!({
        "kind": "Prompt",
        "name": "TestAgent",
        "description": "A test agent",
        "instructions": "You are a helpful assistant.",
    }));
    assert_eq!(agent.info().name.as_deref(), Some("TestAgent"));
    let instructions = agent.options().instructions.clone();
    assert_eq!(instructions, Some("You are a helpful assistant.".into()));
}

#[test]
fn test_create_agent_from_dict_matches_yaml() {
    let yaml = "
kind: Prompt
name: TestAgent
description: A test agent
instructions: You are a helpful assistant.
";
    let from_value = make(json!({
        "kind": "Prompt",
        "name": "TestAgent",
        "description": "A test agent",
        "instructions": "You are a helpful assistant.",
    }));
    let from_yaml = factory().agent_from_yaml(yaml).unwrap();
    assert_eq!(from_yaml.info().name, from_value.info().name);
    assert_eq!(from_yaml.info().description, from_value.info().description);
    assert_eq!(
        from_yaml.options().instructions,
        from_value.options().instructions
    );
}

#[test]
fn test_create_agent_from_dict_invalid_kind_raises() {
    let definition = json!({"kind": "Resource", "name": "TestResource"}).into();
    let error = AgentFactory::new()
        .agent_from_value(&definition)
        .unwrap_err();
    let expected = "Only definitions for a PromptAgent are supported for agent creation.";
    assert_eq!(
        (error.kind(), error.message()),
        (ErrorKind::Agent, expected)
    );
}

#[test]
fn test_create_agent_from_dict_without_model_or_client_raises() {
    let definition = json!({
        "kind": "Prompt", "name": "TestAgent", "instructions": "You are helpful.",
    });
    let error = AgentFactory::new().agent_from_value(&definition.into());
    let error = error.unwrap_err();
    assert!(
        error.message().starts_with("ChatClient must be provided"),
        "{error}"
    );
}

#[test]
fn test_create_agent_from_dict_output_schema_in_default_options() {
    let agent = make(json!({
        "kind": "Prompt",
        "name": "TestAgent",
        "instructions": "You are helpful.",
        "outputSchema": {
            "properties": {
                "answer": {"type": "string", "required": true, "description": "The answer."},
            },
        },
    }));
    let Some(ResponseFormat::JsonSchema(format)) = &agent.options().response_format else {
        panic!("no schema")
    };
    let expected = json!({
        "type": "object",
        "properties": {"answer": {"type": "string", "description": "The answer."}},
        "required": ["answer"],
        "additionalProperties": false,
    });
    assert_eq!(*format.schema, expected);
}

#[test]
fn test_create_agent_from_dict_chat_options_in_default_options() {
    let agent = make(json!({
        "kind": "Prompt",
        "name": "TestAgent",
        "instructions": "You are helpful.",
        "model": {"options": {"temperature": 0.7, "topP": 0.9}},
    }));
    let options = agent.options();
    assert_eq!((options.temperature, options.top_p), (Some(0.7), Some(0.9)));
}

#[test]
fn test_create_agent_from_dict_preserves_reused_model_options() {
    for (word, expected) in [
        (Some("auto"), ToolChoice::AUTO),
        (Some("required"), ToolChoice::REQUIRED),
        (Some("none"), ToolChoice::NONE),
        (None, ToolChoice::AUTO),
    ] {
        let mut more = json!({"custom_option": {"nested": ["value"]}});
        if let Some(word) = word {
            more["chatToolMode"] = word.into();
        }
        let definition: Value = json!({
            "kind": "Prompt",
            "name": "ReusableAgent",
            "model": {"options": {"additionalProperties": more}},
        })
        .into();
        let original = definition.clone();
        for _ in 0..2 {
            let agent = factory().agent_from_value(&definition).unwrap();
            assert_eq!(agent.options().tool_choice.as_ref(), Some(&expected));
            let custom = &agent.options().extra["custom_option"];
            assert_eq!(*custom, json!({"nested": ["value"]}));
        }
        assert_eq!(definition, original);
    }
}

#[tokio::test]
async fn test_additional_model_options_reach_openai_request() {
    let chat = json!({
        "id": "chatcmpl-1",
        "object": "chat.completion",
        "created": 0,
        "model": "gpt-4o-mini",
        "choices": [{
            "index": 0, "message": {"role": "assistant", "content": "hi"}, "finish_reason": "stop",
        }],
    });
    let responses = json!({
        "id": "resp_1",
        "object": "response",
        "created_at": 0,
        "model": "gpt-4o-mini",
        "status": "completed",
        "output": [{
            "type": "message",
            "id": "msg_1",
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": "hi", "annotations": []}],
        }],
    });
    for (api_type, body) in [("Chat", chat), ("Responses", responses)] {
        let service = FakeTransport::new().reply(HttpReply::json(&body));
        let (one, other) = (service.clone(), service.clone());
        let factory = AgentFactory::new()
            .provider("OpenAI.Chat", move |request| {
                let client = OpenAiChatCompletionClient::builder().transport(one.clone());
                Ok(Arc::new(client.model(request.model()).build()?))
            })
            .provider("OpenAI.Responses", move |request| {
                let client = OpenAiChatClient::builder().transport(other.clone());
                Ok(Arc::new(client.model(request.model()).build()?))
            });
        let definition = json!({
            "kind": "Prompt",
            "name": "ExtraOptionsAgent",
            "model": {
                "id": "gpt-4o-mini",
                "provider": "OpenAI",
                "apiType": api_type,
                "options": {"temperature": 0.2, "user": "alice"},
            },
        });
        let agent = factory.agent_from_value(&definition.into()).unwrap();
        let answer = in_time(agent.run("hello")).await.unwrap();
        assert_eq!(answer.text(), "hi");
        let sent = &service.bodies()[0];
        assert_eq!(
            (&sent["user"], &sent["temperature"]),
            (&json!("alice"), &json!(0.2))
        );
        assert_eq!(sent["model"], "gpt-4o-mini");
        assert!(sent.get("additional_chat_options").is_none());
    }
}

/// Makes one agent, with or without waiting for it, and gives the features of the process.
async fn features_after(from_file: bool) -> Option<String> {
    let definition = "kind: Prompt\nname: TestAgent\ninstructions: You are a helpful assistant.\n";
    if from_file {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("agent.yaml");
        std::fs::write(&path, definition).unwrap();
        in_time(factory().agent_from_file(&path)).await.unwrap();
    } else {
        factory().agent_from_yaml(definition).unwrap();
    }
    feature_token(&Settings::default())
}

fn agent_used() -> String {
    format!("v1.{:x}", 1_u128 << features::DECLARATIVE_AGENT)
}

#[tokio::test]
async fn test_create_agent_from_dict_marks_declarative_agent_used() {
    let _process = FreshProcess::start();
    assert_eq!(feature_token(&Settings::default()), None);
    assert_eq!(features_after(false).await, Some(agent_used()));
}

#[tokio::test]
async fn test_create_agent_from_dict_async_marks_declarative_agent_used() {
    let _process = FreshProcess::start();
    assert_eq!(features_after(true).await, Some(agent_used()));
}
