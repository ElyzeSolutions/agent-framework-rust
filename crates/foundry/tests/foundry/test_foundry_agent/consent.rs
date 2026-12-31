use agent_framework_core::types::Content;
use serde_json::json;

use crate::agents::agent_client;
use crate::consents::{gives_nothing, shows_event, shows_item, update};

#[test]
fn test_parse_chunk_surfaces_oauth_consent_request() {
    shows_item(agent_client);
}

#[test]
fn test_parse_chunk_skips_non_https_oauth_consent() {
    let link = json!("http://insecure.example.com/login");
    gives_nothing(agent_client, "oauth-item-2", link);
}

#[test]
fn test_parse_chunk_handles_missing_consent_link() {
    gives_nothing(agent_client, "oauth-item-3", json!(null));
}

#[test]
fn test_parse_chunk_handles_empty_string_consent_link() {
    gives_nothing(agent_client, "oauth-item-4", json!(""));
}

#[test]
fn test_parse_chunk_surfaces_oauth_consent_requested_event() {
    shows_event(agent_client);
}

#[test]
fn test_parse_chunk_delegates_non_oauth_events_to_super() {
    let event = json!({
        "type": "response.output_text.delta",
        "item_id": "m",
        "output_index": 0,
        "content_index": 0,
        "delta": "text",
    });
    let update = update(agent_client, event);
    assert_eq!(
        update
            .contents
            .iter()
            .map(Content::as_text)
            .collect::<Vec<_>>(),
        [Some("text")]
    );
}
