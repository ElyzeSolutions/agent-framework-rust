//! What the model gets when the agent keeps only the newest groups, and each turn has another worker.

use std::sync::Arc;

use agent_framework_agent::SessionHistory;
use agent_framework_compaction::{CompactionProvider, SlidingWindowStrategy};
use agent_framework_core::History;
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::history::rows;
use crate::host::Host;
use crate::service::{builder, durable};

#[tokio::test]
async fn test_sample_fourth_model_call_observes_four_prior_groups_after_cold_reloads() {
    for is_history_first in [false, true] {
        let mut raw: Option<Value> = None;
        let mut calls = Vec::new();
        for turn in 1..=4 {
            let mut reply = say("reply");
            reply.messages[0].message_id = Some(format!("a{turn}"));
            let model = FakeClient::new([reply]);
            let window = SlidingWindowStrategy::new(4).unwrap();
            let compaction = CompactionProvider::new().with_after(Arc::new(window));
            let history = History::new(SessionHistory::new().skip_excluded());
            let agent = if is_history_first {
                builder(&model).provider(history).provider(compaction)
            } else {
                builder(&model).provider(compaction).provider(history)
            };
            let mut host = Host::new(durable(agent));
            if let Some(raw) = &raw {
                host = host.with_state(raw);
            }
            let question = json!({"type": "message", "role": "user", "message_id": format!("u{turn}"),
                "contents": [{"type": "text", "text": "question"}]});
            let request = json!({"message": "question", "correlationId": format!("turn-{turn}"),
                "contextMessages": [question]});
            assert_eq!(host.run(request).await.text(), "reply");
            let request = model.requests().remove(0);
            let ids = request.messages.visible().map(|one| one.message_id.clone());
            calls.push(ids.map(Option::unwrap).collect::<Vec<_>>());
            // The conversation itself stays complete.
            let saved = rows(&host.state());
            let saved: Vec<_> = saved.iter().map(|row| row["messageId"].clone()).collect();
            let all: Vec<_> = (1..=turn)
                .flat_map(|turn| [format!("u{turn}"), format!("a{turn}")])
                .collect();
            assert_eq!(json!(saved), json!(all));
            let state = host.raw();
            for part in ["terminalResults", "completionReceipts"] {
                assert_eq!(state["data"][part].as_object().unwrap().len(), turn);
            }
            assert!(state["data"].get("truncation").is_none());
            raw = Some(state);
        }
        assert_eq!(calls[0], ["u1"]);
        assert_eq!(calls[1], ["u1", "a1", "u2"]);
        assert_eq!(calls[2], ["u1", "a1", "u2", "a2", "u3"]);
        // The steps after a run have the opposite order. A history in front saves the new turn after the compaction.
        let newest = ["u1", "a1", "u2", "a2", "u3", "a3", "u4"];
        let first = if is_history_first { 0 } else { 2 };
        assert_eq!(calls[3], newest[first..]);
    }
}
