use std::sync::Arc;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{ChatResponseUpdate, Content, Role};
use agent_framework_testkit::Logs;
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder, WorkflowEvent};
use futures_util::TryStreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::agents::Script;
use crate::answers::{added, body, with};
use crate::consents::{shows_item, update};
use crate::foundry::{client_of, consents, read, send};
use crate::requests::{Service, hello, run};

/// Has an error text in the log for an item with this link.
fn refuses(link: Value, id: &str, reason: &str) {
    let logs = Logs::start();
    let update = update(client_of, item(json!(id), link));
    assert!(update.contents.is_empty(), "{:?}", update.contents);
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains(reason), "{warnings}");
    assert!(warnings.contains(id), "{warnings}");
}

fn output_item(id: Value, link: Value) -> Value {
    json!({
        "type": "oauth_consent_request",
        "id": id,
        "consent_link": link,
        "server_label": "Foundry Toolbox",
    })
}

fn item(id: Value, link: Value) -> Value {
    added(&output_item(id, link))
}

fn event(id: &str) -> Value {
    let mut event = output_item(json!(id), json!("https://consent.example.com/authorize"));
    event["type"] = "response.oauth_consent_requested".into();
    event
}

fn consent_of(update: &ChatResponseUpdate) -> Value {
    let [consent] = <[_; 1]>::try_from(consents(&update.contents)).unwrap();
    consent
}

/// The contents of an answer that comes in one piece.
fn whole_answer(id: Value) -> Vec<Content> {
    let item = output_item(id, json!("https://consent.example.com/auth"));
    let answer = with(json!({"output": [item]}));
    let client = client_of(&Service::with(StatusCode::OK, &answer));
    let answer = send(&client, hello(ChatOptions::default())).unwrap();
    let [message] = <[_; 1]>::try_from(answer.messages).unwrap();
    message.contents
}

#[test]
fn test_validate_consent_link_accepts_valid_https() {
    let link = "https://consent.example.com/auth?code=123";
    let update = update(client_of, item(json!("item-1"), json!(link)));
    assert_eq!(consent_of(&update)["consent_link"], link);
}

#[test]
fn test_validate_consent_link_rejects_http() {
    let link = json!("http://insecure.example.com/login");
    refuses(link, "item-2", "non-HTTPS");
}

#[test]
fn test_validate_consent_link_rejects_empty_netloc() {
    refuses(json!("https:///path"), "item-3", "non-HTTPS");
}

#[test]
fn test_validate_consent_link_rejects_non_url() {
    refuses(json!("not-a-url"), "item-4", "non-HTTPS");
}

#[test]
fn test_returns_none_for_unrelated_event() {
    let event = json!({
        "type": "response.output_text.delta",
        "item_id": "m",
        "output_index": 0,
        "content_index": 0,
        "delta": "text",
    });
    let update = update(client_of, event);
    assert_eq!(consents(&update.contents), Vec::<Value>::new());
    assert_eq!(update.contents[0].as_text(), Some("text"));
}

#[test]
fn test_returns_none_for_event_without_type() {
    let service = Service::with_text(StatusCode::OK, body(&[json!({"id": "x"})]));
    let read = read(&client_of(&service), hello(ChatOptions::default()));
    let contents = read.updates.iter().flat_map(|update| &update.contents);
    let contents: Vec<_> = contents.cloned().collect();
    assert_eq!(consents(&contents), Vec::<Value>::new());
}

#[test]
fn test_parses_output_item_added_with_valid_link() {
    let update = update(
        client_of,
        item(json!("i"), json!("https://consent.example.com/auth")),
    );
    assert_eq!(update.role, Some(Role::ASSISTANT));
    assert_eq!(update.model.as_deref(), Some("test-model"));
    let consent = consent_of(&update);
    assert_eq!(consent["consent_link"], "https://consent.example.com/auth");
    let labels = json!({
        "server_label": "Foundry Toolbox",
        "openai": {"server_label": "Foundry Toolbox"},
    });
    assert_eq!(consent["additional_properties"], labels);
}

#[test]
fn test_parses_top_level_consent_requested_event() {
    let consent = consent_of(&update(client_of, event("consent-event-1")));
    let link = "https://consent.example.com/authorize";
    assert_eq!(consent["consent_link"], link);
    let labels = &consent["additional_properties"]["openai"];
    assert_eq!(labels["server_label"], "Foundry Toolbox");
}

#[test]
fn test_empty_contents_for_non_https_link() {
    let link = json!("http://bad.example.com/login");
    refuses(link, "item-http", "non-HTTPS");
}

#[test]
fn test_empty_contents_for_missing_consent_link() {
    refuses(json!(null), "item-none", "without valid consent_link");
}

#[test]
fn test_empty_contents_for_empty_string_consent_link() {
    refuses(json!(""), "item-empty", "without valid consent_link");
}

#[test]
fn test_empty_contents_for_https_empty_netloc() {
    refuses(json!("https:///path"), "item-no-netloc", "non-HTTPS");
}

#[test]
fn test_output_item_added_keeps_provider_item_id() {
    let consent = consent_of(&shows_item(client_of));
    assert_eq!(consent["id"], "oauth-item-1");
}

#[test]
fn test_top_level_consent_requested_event_keeps_event_id() {
    let consent = consent_of(&update(client_of, event("consent-event-7")));
    assert_eq!(consent["id"], "consent-event-7");
}

#[test]
fn test_non_streaming_output_item_keeps_provider_item_id() {
    let contents = whole_answer(json!("oauth-item-9"));
    assert_eq!(consents(&contents)[0]["id"], "oauth-item-9");
    assert!(contents[0].user_input_request);
}

#[test]
fn test_consent_content_without_string_id_has_no_id() {
    let consents = consents(&whole_answer(json!(null)));
    assert_eq!(consents.len(), 1);
    assert_eq!(consents[0].get("id"), None);
}

/// The agent is a real one here: its client reads the consent out of the answer.
#[test]
fn test_workflow_pauses_for_oauth_consent_request() {
    for is_streamed in [false, true] {
        let link = json!("https://consent.example.com/auth");
        let item = output_item(json!("oauth-item-wf"), link);
        let script = Script::new([with(json!({"output": [item]}))]);
        let agent = AgentExecutor::new(Arc::new(script.agent())).id("consent_exec");
        let builder = WorkflowBuilder::new(agent.build().unwrap());
        let workflow = builder.build().unwrap();
        let start = workflow.run("connect my calendar".to_owned());
        let events: Vec<WorkflowEvent> = run(async {
            if is_streamed {
                start.stream().try_collect().await.unwrap()
            } else {
                start.await.unwrap().events().to_vec()
            }
        });
        let ids = events.iter().filter_map(|event| match event {
            WorkflowEvent::Request(request) => Some(request.request_id.as_str()),
            _ => None,
        });
        assert_eq!(ids.collect::<Vec<_>>(), ["oauth-item-wf"]);
    }
}
