//! What both clients show of a request for a consent.

use agent_framework_core::types::{ChatResponseUpdate, Role};
use agent_framework_core::{ChatClient, ChatOptions};
use agent_framework_openai::response::RawJson;
use agent_framework_testkit::Logs;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{added, body};
use crate::foundry::{consents, read};
use crate::requests::{Service, hello};

/// The update of one event at the start of a stream.
pub fn update<C: ChatClient>(client: fn(&Service) -> C, event: Value) -> ChatResponseUpdate {
    let end = json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}});
    let service = Service::with(StatusCode::OK, &json!(body(&[event.clone(), end])));
    let mut read = read(&client(&service), hello(ChatOptions::default()));
    assert_eq!(read.updates.len(), 2, "{:?}", read.end);
    let update = read.updates.swap_remove(0);
    let raw = update.raw.get::<RawJson>().unwrap();
    assert_eq!(raw.read::<Value>().unwrap(), event);
    update
}

fn item(id: &str, link: Value) -> Value {
    added(&json!({"type": "oauth_consent_request", "consent_link": link, "id": id}))
}

/// The item gives no content, and a warning with its id.
pub fn gives_nothing<C: ChatClient>(client: fn(&Service) -> C, id: &str, link: Value) {
    let logs = Logs::start();
    let update = update(client, item(id, link));
    assert!(update.contents.is_empty(), "{:?}", update.contents);
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains(id), "{warnings}");
}

/// The item gives one consent with its link and its id.
pub fn shows_item<C: ChatClient>(client: fn(&Service) -> C) -> ChatResponseUpdate {
    let link = "https://consent-host.example.com/login?data=abc123";
    let update = update(client, item("oauth-item-1", json!(link)));
    let [consent] = <[_; 1]>::try_from(consents(&update.contents)).unwrap();
    assert_eq!(consent["consent_link"], link);
    assert_eq!(consent["id"], "oauth-item-1");
    assert_eq!(update.role, Some(Role::ASSISTANT));
    update
}

/// The event gives one consent with its link.
pub fn shows_event<C: ChatClient>(client: fn(&Service) -> C) {
    let link = "https://consent-host.example.com/authorize?code=xyz";
    let event = json!({
        "type": "response.oauth_consent_requested",
        "consent_link": link,
        "id": "consent-event-1",
    });
    let update = update(client, event);
    let [consent] = <[_; 1]>::try_from(consents(&update.contents)).unwrap();
    assert_eq!(consent["consent_link"], link);
    assert_eq!(update.role, Some(Role::ASSISTANT));
}
