use agent_framework_core::ChatOptions;
use http::StatusCode;
use serde_json::json;

use crate::answers::with;
use crate::consents::{gives_nothing, shows_event, shows_item};
use crate::foundry::{client_of, consents, send};
use crate::requests::{Service, hello, whole};

#[test]
fn test_parse_chunk_surfaces_oauth_consent_request() {
    let update = shows_item(client_of);
    assert_eq!(update.model.as_deref(), Some("test-model"));
}

#[test]
fn test_parse_chunk_skips_non_https_oauth_consent() {
    let link = json!("http://insecure.example.com/login");
    gives_nothing(client_of, "oauth-item-2", link);
}

#[test]
fn test_parse_chunk_handles_missing_consent_link() {
    gives_nothing(client_of, "oauth-item-3", json!(null));
}

#[test]
fn test_parse_chunk_handles_empty_string_consent_link() {
    gives_nothing(client_of, "oauth-item-4", json!(""));
}

#[test]
fn test_parse_chunk_surfaces_oauth_consent_requested_event() {
    shows_event(client_of);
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
