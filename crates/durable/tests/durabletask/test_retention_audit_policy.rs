//! A copy of the conversation in the state, beside a history of the program, follows the rules for the size too.

use agent_framework_agent::SessionHistory;
use agent_framework_core::History;
use agent_framework_core::types::Message;
use agent_framework_durable::{Retention, RetentionMode};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::history::{message, rows};
use crate::host::Host;
use crate::retention::ids;
use crate::service::{Store, builder, durable, saved_session};
use crate::state::empty;
use crate::watch::Watch;

fn seed() -> Value {
    let entry = |kind: &str, turn: &str, role: &str, id: &str, content: Value| {
        json!({
            "$type": kind, "correlationId": turn, "createdAt": "2026-01-02T03:04:05+00:00",
            "messages": [{"role": role, "messageId": id, "contents": [content]}],
        })
    };
    let text = |text: &str| json!({"$type": "text", "text": text});
    let call = json!({"$type": "functionCall", "callId": "pending-tool", "name": "lookup", "arguments": "{}"});
    let mut state = empty("2.0.0");
    state["data"]["conversationHistory"] = json!([
        entry("request", "system", "system", "policy", text("keep policy")),
        entry("request", "old", "user", "old-user", text("old question")),
        entry(
            "response",
            "old",
            "assistant",
            "old-assistant",
            text("old answer")
        ),
        entry("response", "pending", "assistant", "pending-call", call),
    ]);
    state["data"]["pythonIngestion"] = json!({
        "profile": "agent-framework-python.ingestion", "version": 1,
        "messages": {"prior-occurrence": ["a".repeat(64)]},
    });
    state["data"]["session"] = json!({
        "session_id": "@history-findings@retention-probe",
        "state": {"unrelated": {"values": [false, 0, null]}},
    });
    state["data"]["extensionData"] = json!({"opaque": [false, 0, null]});
    state
}

#[tokio::test]
async fn test_real_entity_audit_inherits_retention_without_accepting_the_primarys_unselected_input()
{
    for (mode, removed) in [
        (RetentionMode::FollowCompaction, 2),
        (RetentionMode::KeepAll, 0),
    ] {
        let primary = Store::new("external");
        let before = [
            message("user", "old question", "old-user"),
            message("assistant", "old answer", "old-assistant"),
        ];
        primary.saved.lock().unwrap().extend(before);
        let watch = Watch {
            hides_all: true,
            ..Watch::default()
        };
        let client = FakeClient::new([say("answer-1")]);
        let agent = builder(&client)
            .provider(History::new(primary.clone()))
            .provider(watch.after())
            .provider(History::new(SessionHistory::new()).write_only());
        let agent = durable(agent).with_retention(Retention::new().with_mode(mode));
        let mut host = Host::new(agent).with_state(&seed());
        let inputs = ["first", "second"].map(|text| json!(message("user", text, text)));
        let request = json!({
            "message": "unused", "correlationId": "current", "contextMessages": inputs,
            "contextMessageIds": ["first-occurrence", "second-occurrence"],
        });
        let answer = host.run(request.clone()).await;
        assert_eq!((answer.text().as_str(), host.writes), ("answer-1", 1));
        // The model gets the history of the program, and not the copy.
        let requests = client.requests();
        let sent = requests[0].messages.visible().map(Message::text);
        assert_eq!(
            sent.collect::<Vec<_>>(),
            ["old question", "old answer", "first", "second"]
        );
        assert_eq!(watch.seen().len(), 1);
        assert_eq!(watch.seen()[0].len(), 7);

        let state = host.state();
        let left = ids(&state);
        assert_eq!(left.len(), 7 - removed);
        assert_eq!(left.contains(&"old-user".to_owned()), removed == 0);
        assert!(left.contains(&"policy".to_owned()) && left.contains(&"pending-call".to_owned()));
        assert!(
            rows(&state)
                .iter()
                .all(|row| row["extensionData"]["_excluded"] == true)
        );
        let data = &host.raw()["data"];
        let gone = data["truncation"]["evictedMessageCount"].as_u64();
        assert_eq!(gone.unwrap_or(0), removed as u64);
        assert_eq!(data["extensionData"], json!({"opaque": [false, 0, null]}));
        let session = &saved_session(&host)["state"];
        assert_eq!(session["unrelated"], json!({"values": [false, 0, null]}));
        assert!(session.get("in_memory").is_none());
        let taken = data["pythonIngestion"]["messages"].as_object().unwrap();
        assert_eq!(taken["prior-occurrence"], json!(["a".repeat(64)]));
        assert_eq!(taken.len(), 3);

        let again = host.run(request).await;
        assert_eq!(json!(again), json!(answer));
        assert_eq!((host.writes, client.calls()), (1, 1));
    }
}
