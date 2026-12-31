use agent_framework_core::ChatOptions;
use agent_framework_core::types::{ChatResponseUpdate, Role};
use agent_framework_openai::response::RawJson;
use agent_framework_testkit::Logs;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{added, body, with};
use crate::foundry::{client_of, consents, read, send};
use crate::requests::{Service, hello, whole};

/// The update of one event at the start of a stream.
fn update(event: Value) -> ChatResponseUpdate {
    let end = json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}});
    let service = Service::with(StatusCode::OK, &json!(body(&[event.clone(), end])));
    let mut read = read(&client_of(&service), hello(ChatOptions::default()));
    assert_eq!(read.updates.len(), 2, "{:?}", read.end);
    let update = read.updates.swap_remove(0);
    let raw = update.raw.get::<RawJson>().unwrap();
    assert_eq!(raw.read::<Value>().unwrap(), event);
    update
}

fn item(id: &str, link: Value) -> Value {
    added(&json!({"type": "oauth_consent_request", "consent_link": link, "id": id}))
}

fn gives_nothing(id: &str, link: Value) {
    let logs = Logs::start();
    let update = update(item(id, link));
    assert!(update.contents.is_empty(), "{:?}", update.contents);
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains(id), "{warnings}");
}

#[test]
fn test_parse_chunk_surfaces_oauth_consent_request() {
    let link = "https://consent-host.example.com/login?data=abc123";
    let update = update(item("oauth-item-1", json!(link)));
    let [consent] = <[_; 1]>::try_from(consents(&update.contents)).unwrap();
    assert_eq!(consent["consent_link"], link);
    assert_eq!(consent["id"], "oauth-item-1");
    assert_eq!(update.role, Some(Role::ASSISTANT));
    assert_eq!(update.model.as_deref(), Some("test-model"));
}

#[test]
fn test_parse_chunk_skips_non_https_oauth_consent() {
    gives_nothing("oauth-item-2", json!("http://insecure.example.com/login"));
}

#[test]
fn test_parse_chunk_handles_missing_consent_link() {
    gives_nothing("oauth-item-3", json!(null));
}

#[test]
fn test_parse_chunk_handles_empty_string_consent_link() {
    gives_nothing("oauth-item-4", json!(""));
}

#[test]
fn test_parse_chunk_surfaces_oauth_consent_requested_event() {
    let link = "https://consent-host.example.com/authorize?code=xyz";
    let update = update(json!({
        "type": "response.oauth_consent_requested",
        "consent_link": link,
        "id": "consent-event-1",
    }));
    let [consent] = <[_; 1]>::try_from(consents(&update.contents)).unwrap();
    assert_eq!(consent["consent_link"], link);
    assert_eq!(update.role, Some(Role::ASSISTANT));
}

#[test]
fn test_get_response_non_streaming_surfaces_oauth_consent_request() {
    let link = "https://consent-host.example.com/login?data=abc123";
    let item = json!({
        "type": "oauth_consent_request",
        "id": "oauth-item-1",
        "consent_link": link,
        "server_label": "github",
    });
    let answer = with(json!({"id": "resp_consent", "status": "incomplete", "output": [item]}));
    let service = Service::with(StatusCode::OK, &answer);
    let answer = send(&client_of(&service), whole(hello(ChatOptions::default()))).unwrap();
    let [message] = <[_; 1]>::try_from(answer.messages).unwrap();
    let [consent] = <[_; 1]>::try_from(consents(&message.contents)).unwrap();
    assert_eq!(consent["consent_link"], link);
}
