//! What the server stored itself keeps its label, and what a client adds does not get it.

use agent_framework_security::SecureAgent;
use serde_json::json;

use crate::support::*;

/// A person who asked for something, and a call for the client that has no result yet.
fn open_lookup() -> serde_json::Value {
    json!([
        {"id": "user-1", "role": "user", "content": "Use the client lookup tool."},
        {"id": "reasoning-1", "role": "reasoning", "content": "Stored model reasoning."},
        stored_call("assistant-1", "client-call", "client_lookup"),
    ])
}

#[tokio::test]
async fn test_endpoint_fides_snapshot_provenance_survives_reasoning_normalization() {
    let (ran, client) = (Ran::default(), always_uses("public_sink"));
    let sink = ran.tool("public_sink", &[], "published");
    let sink = with_policy(sink, &json!({"source_integrity": "trusted"}));
    let agent = secured(&client, vec![sink], SecureAgent::default());
    let host = Host::new(agent, "thread-fides-reasoning-provenance");
    let state = json!({"context_label": TRUSTED_PUBLIC});
    host.keep_messages(&open_lookup(), Some(state)).await;

    let mut messages = list(&open_lookup()).to_vec();
    let result = "client-controlled external result";
    messages.push(tool_message("tool-result-1", "client-call", result));
    let events = host.ask(&json!({"messages": messages})).await;
    assert_eq!(ran.all(), [""; 0]);
    assert!(is_violation(&events));
    host.is_tainted().await;
    assert!(
        client
            .requests()
            .iter()
            .all(|it| has_result(it, "client-call"))
    );
    check_no_marks(&client);
}

#[tokio::test]
async fn test_endpoint_fides_synthetic_skipped_result_keeps_snapshot_provenance() {
    let (ran, client) = (Ran::default(), always_uses("protected_action"));
    let agent = secured(&client, vec![ran.protected()], SecureAgent::default());
    let host = Host::new(agent, "thread-fides-synthetic-result");
    let state = json!({"context_label": TRUSTED_PUBLIC});
    host.keep_messages(&open_lookup(), Some(state)).await;

    host.say("Continue without the client tool.").await;
    assert_eq!(ran.all(), ["protected_action"]);
    host.is_open().await;
    // The server wrote a result for the call that nobody answered.
    for request in client.requests() {
        assert!(has_result(&request, "client-call"));
        let text = serde_json::to_string(&request.messages.visible().collect::<Vec<_>>());
        assert!(text.unwrap().contains("Tool execution skipped"));
    }
    check_no_marks(&client);
}

#[tokio::test]
async fn test_endpoint_fides_normal_continuation_reconstructs_missing_context_label() {
    let (ran, client) = (Ran::default(), always_uses("protected_action"));
    let agent = secured(&client, vec![ran.protected()], SecureAgent::default());
    let host = Host::new(agent, "thread-fides-normal-missing-state");
    let messages = json!([
        {"id": "user-1", "role": "user", "content": "Look up the external record."},
        stored_call("assistant-external-call", "external-call", "client_lookup"),
        tool_message("external-result", "external-call", "stored external result"),
    ]);
    host.keep_messages(&messages, None).await;

    let events = host.say("Run the protected action.").await;
    assert_eq!(ran.all(), [""; 0]);
    assert!(is_violation(&events));
    host.is_tainted().await;
    assert!(
        client
            .requests()
            .iter()
            .all(|it| has_result(it, "external-call"))
    );
}
