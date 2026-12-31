//! A person confirms a change of the state. No model works then, but the conversation gets longer.

use agent_framework_ag_ui::ConversationKeeper;
use agent_framework_security::SecureAgent;
use agent_framework_testkit::{FakeClient, Reply};
use serde_json::{Value, json};

use crate::support::*;

/// A conversation with a result from outside and a question about a plan.
fn asks_after_result() -> Value {
    json!([
        {"id": "user-1", "role": "user", "content": "Look up the external record"},
        stored_call("assistant-external-call", "external-call", "client_lookup"),
        tool_message("external-result", "external-call", "stored external result"),
        stored_call("assistant-confirm-call", "confirm-call", "confirm_changes"),
    ])
}

fn accepted() -> String {
    json!({"accepted": true, "steps": []}).to_string()
}

fn protected() -> (Host, Ran, FakeClient, impl Fn(&str) -> Host) {
    let (ran, client) = (Ran::default(), always_uses("protected_action"));
    let agent = secured(&client, vec![ran.protected()], SecureAgent::default());
    let open = move |thread: &str| Host::with(agent.clone(), with_steps(), thread);
    (open("thread-fides-confirm"), ran, client, open)
}

/// The next turn cannot use the protected tool.
async fn check_blocked(host: &Host, ran: &Ran) {
    host.is_tainted().await;
    assert!(is_violation(&host.say("Run the protected action").await));
    assert_eq!(ran.all(), [""; 0]);
}

#[tokio::test]
async fn test_endpoint_fides_confirm_changes_folds_fresh_client_result() {
    let (host, ran, client, _) = protected();
    let mut both = stored_call("assistant-1", "client-call", "client_lookup");
    let confirm = stored_call("", "confirm-call", "confirm_changes");
    let confirm = confirm["toolCalls"][0].clone();
    both["toolCalls"].as_array_mut().unwrap().push(confirm);
    let messages = json!([{"id": "user-1", "role": "user", "content": "Draft the plan"}, both]);
    let state = json!({"context_label": TRUSTED_PUBLIC});
    host.keep_messages(&messages, Some(state)).await;

    let result = "fresh external client result";
    let answer =
        json!({"accepted": true, "steps": [], "function_call_id": "unknown-confirm-target"});
    host.ask(&json!({"messages": [
        tool_message("client-result-1", "client-call", result),
        tool_message("confirm-result-1", "confirm-call", answer.to_string()),
    ]}))
    .await;
    assert_eq!(client.calls(), 0);
    check_blocked(&host, &ran).await;
}

#[tokio::test]
async fn test_endpoint_fides_confirm_changes_reconstructs_missing_context_label() {
    let (_, ran, client, open) = protected();
    for is_message in [true, false] {
        let host = open(&format!("thread-fides-confirm-missing-{is_message}"));
        host.keep_messages(&asks_after_result(), Some(json!({})))
            .await;
        let calls = client.calls();
        let answer = if is_message {
            json!({"messages": [tool_message("confirm-result", "confirm-call", accepted())]})
        } else {
            let answer = json!({
                "interruptId": "confirm-call",
                "status": "resolved",
                "payload": accepted(),
            });
            json!({"messages": [], "resume": [answer]})
        };
        host.ask(&answer).await;
        assert_eq!(client.calls(), calls);
        check_blocked(&host, &ran).await;
    }
}

/// The service has the conversation, so the messages of the snapshot do not say everything.
#[tokio::test]
async fn test_endpoint_fides_service_confirmation_does_not_reconstruct_incomplete_history() {
    let client = FakeClient::new::<Reply>([]);
    let agent = secured(&client, Vec::new(), SecureAgent::default());
    let options = with_steps().conversation(ConversationKeeper::ServiceThread);
    let host = Host::with(agent, options, "thread-fides-service-confirm-missing-state");
    let state = json!({"history_reconstruction_complete": true});
    host.keep_messages(&asks_after_result(), Some(state)).await;

    let answer = tool_message("confirm-result", "confirm-call", accepted());
    let events = host.send(&json!({"messages": [answer]})).await;
    assert_eq!(list(&codes(&events)).len(), 1);
    assert_eq!(client.calls(), 0);
    let state = host.security(SECURE).await;
    assert!(state.get("context_label").is_none(), "{state}");
}
