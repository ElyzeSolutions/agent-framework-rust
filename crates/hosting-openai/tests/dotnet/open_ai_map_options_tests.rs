use agent_framework_core::types::JsonMap;
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::chat_completions::chat_completions_to_run;
use agent_framework_hosting_openai::responses::{
    ResponsesServer, ResponsesSettings, responses_to_run,
};
use agent_framework_testkit::ScriptedAgent;
use serde_json::{Value, json};

use crate::chat::{PATH, ask, chat_with};
use crate::server::{site_of, text};
use crate::site::Site;

fn strict() -> AllowedOptions {
    AllowedOptions::only([""; 0]).refuse_others()
}

fn server(allowed: AllowedOptions) -> Site {
    let settings = ResponsesSettings {
        allowed,
        ..ResponsesSettings::default()
    };
    let agent = AgentState::new(ScriptedAgent::saying("Hello there."));
    site_of(&ResponsesServer::new(agent).settings(settings))
}

fn map(json: Value) -> JsonMap {
    serde_json::from_value(json).unwrap()
}

async fn refused(allowed: AllowedOptions, more: Value) -> String {
    let mut body = map(json!({"input": "hello"}));
    body.extend(map(more));
    let answer = server(allowed)
        .post("/responses", &Value::Object(body))
        .await;
    assert!(
        answer.text.contains("invalid_request_error"),
        "{}",
        answer.text
    );
    answer.error(400)
}

/// .NET refuses each setting unless the program says more. Python leaves them out with a warning, and is the reference.
#[tokio::test]
async fn responses_default_run_options_factory_is_reject_request_settings() {
    let site = server(AllowedOptions::default());
    let answer = site
        .respond(json!({"input": "hello", "instructions": "be brief"}))
        .await;
    assert_eq!(answer["instructions"], Value::Null);
    let error = refused(
        AllowedOptions::default().refuse_others(),
        json!({"instructions": "be brief"}),
    );
    assert!(error.await.contains("instructions"));
}

#[test]
fn responses_reject_request_settings_returns_null_when_no_settings_specified() {
    let run = responses_to_run(&map(json!({"input": "hi", "model": "gpt-4o"})), &strict()).unwrap();
    let none = agent_framework_core::ChatOptions::default();
    assert_eq!(format!("{:?}", run.options), format!("{none:?}"));
}

#[test]
fn responses_reject_request_settings_throws_when_setting_specified() {
    for (field, value) in [
        ("temperature", json!(0.5)),
        ("top_p", json!(0.5)),
        ("max_output_tokens", json!(100)),
        ("instructions", json!("be brief")),
        ("tools", json!([{}])),
        ("tool_choice", json!("none")),
    ] {
        let mut body = map(json!({"input": "hi"}));
        body.insert(field.to_owned(), value);
        let error = responses_to_run(&body, &strict()).unwrap_err().to_json();
        assert_eq!(error["error"]["param"], field);
        assert!(error["error"]["message"].as_str().unwrap().contains(field));
    }
}

#[tokio::test]
async fn responses_default_endpoint_rejects_request_with_settings_async() {
    assert!(
        refused(strict(), json!({"temperature": 0.5}))
            .await
            .contains("temperature")
    );
}

#[tokio::test]
async fn responses_default_endpoint_rejects_client_function_tools_async() {
    let tools = json!({"tools": [{"type": "function", "name": "client_function"}]});
    assert!(refused(strict(), tools).await.contains("tools"));
}

fn functions() -> AllowedOptions {
    AllowedOptions::only(["function_tools"]).refuse_others()
}

#[tokio::test]
async fn responses_dangerous_client_function_opt_in_does_not_allow_tool_choice_async() {
    let tools = json!([{"type": "function", "name": "client_function"}]);
    let error = refused(
        functions(),
        json!({"tools": tools, "tool_choice": "required"}),
    );
    assert!(error.await.contains("tool_choice"));
}

#[tokio::test]
async fn responses_dangerous_client_function_opt_in_does_not_allow_other_tool_types_async() {
    let error = refused(functions(), json!({"tools": [{"type": "web_search"}]}));
    assert!(error.await.contains("tools"));
}

#[tokio::test]
async fn responses_default_endpoint_rejects_unrecognized_tool_choice_async() {
    let error = refused(strict(), json!({"tool_choice": "unsupported"}));
    assert!(error.await.contains("tool_choice"));
}

#[tokio::test]
async fn responses_configured_endpoint_honors_request_settings_async() {
    let site = server(AllowedOptions::all());
    let answer = site
        .respond(json!({"input": "hello", "temperature": 0.5}))
        .await;
    assert_eq!(text(&answer), "Hello there.");
    assert_eq!(answer["temperature"], 0.5);
}

#[tokio::test]
async fn chat_completions_default_run_options_factory_is_reject_request_settings() {
    let agent = ScriptedAgent::saying("Hello there.");
    let mut body = ask("hello");
    body["tools"] = json!([{"type": "function", "function": {"name": "f"}}]);
    let site = chat_with(agent.clone(), AllowedOptions::default());
    site.complete(&body).await;
    assert!(agent.requests()[0].options.tools.is_empty());
    let site = chat_with(agent, AllowedOptions::default().refuse_others());
    assert!(site.post(PATH, &body).await.error(400).contains("tools"));
}

#[test]
fn chat_completions_reject_request_settings_returns_null_when_no_settings_specified() {
    let run = chat_completions_to_run(&map(ask("hi")), &strict()).unwrap();
    let none = agent_framework_core::ChatOptions::default();
    assert_eq!(format!("{:?}", run.options), format!("{none:?}"));
}

#[test]
fn chat_completions_reject_request_settings_throws_when_setting_specified() {
    for (field, value) in [
        ("temperature", json!(0.5)),
        ("top_p", json!(0.5)),
        ("max_completion_tokens", json!(100)),
        ("frequency_penalty", json!(0.5)),
        ("presence_penalty", json!(0.5)),
        ("seed", json!(42)),
        ("stop", json!(["stop"])),
        ("response_format", json!({"type": "json_object"})),
        ("tools", json!([{}])),
        ("tool_choice", json!("none")),
    ] {
        let mut body = ask("hi");
        body[field] = value;
        let error = chat_completions_to_run(&map(body), &strict()).unwrap_err();
        assert_eq!(error.param.as_deref(), Some(field));
        assert!(error.message.contains(field));
    }
}

#[tokio::test]
async fn chat_completions_default_endpoint_rejects_request_with_settings_async() {
    let site = chat_with(ScriptedAgent::saying("Hello there."), strict());
    let mut body = ask("hello");
    body["temperature"] = json!(0.5);
    let answer = site.post(PATH, &body).await;
    assert!(answer.text.contains("invalid_request_error"));
    assert!(answer.error(400).contains("temperature"));
}

#[tokio::test]
async fn chat_completions_configured_endpoint_honors_request_settings_async() {
    let agent = ScriptedAgent::saying("Hello there.");
    let site = chat_with(agent.clone(), AllowedOptions::only(["temperature"]));
    let mut body = ask("hello");
    body["temperature"] = json!(0.5);
    site.complete(&body).await;
    assert_eq!(agent.requests()[0].options.temperature, Some(0.5));
}
