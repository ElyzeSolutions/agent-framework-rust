//! The stored conversation during one run.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_ag_ui::{MemorySnapshots, SnapshotStore, ThreadSession, extend_history};

use futures_util::FutureExt as _;

use crate::logs::logs_of;
use crate::support::*;

/// A session without a store or without a scope.
async fn closed(store: Option<Arc<dyn SnapshotStore>>, scope: Option<&str>) -> ThreadSession {
    ThreadSession::open(store, scope, "t1").await.unwrap()
}

fn hello() -> Value {
    json!([{"id": "m1", "role": "user", "content": "hi"}])
}

mod test_open_unscoped {
    use super::*;

    #[tokio::test]
    async fn test_open_without_store_is_disabled() {
        let session = closed(None, Some("user-1")).await;
        assert!(!session.is_enabled());
        assert!(session.stored().is_none());
    }

    #[tokio::test]
    async fn test_open_without_scope_is_disabled() {
        let session = closed(Some(Arc::new(MemorySnapshots::new())), None).await;
        assert!(!session.is_enabled());
        assert!(session.stored().is_none());
    }
}

mod test_open_scoped {
    use super::*;

    #[tokio::test]
    async fn test_open_loads_stored_snapshot() {
        let fields = json!({"messages": hello(), "state": {"counter": 1}});
        let store = store_with("user-1", "t1", &fields).await;
        let session = open_thread(&store, "user-1", "t1").await;
        assert!(session.is_enabled());
        let stored = session.stored().expect("a snapshot");
        assert_eq!(Value::from_iter(stored.messages.clone()), hello());
        assert_eq!(stored.state, Some(object(&json!({"counter": 1}))));
    }

    #[tokio::test]
    async fn test_open_with_no_prior_snapshot_is_enabled_but_empty() {
        let session = open_thread(&Arc::default(), "user-1", "t1").await;
        assert!(session.is_enabled());
        assert!(session.stored().is_none());
    }
}

mod test_hydrate_events {
    use super::*;

    /// The events of a replay of this snapshot.
    async fn replay(fields: &Value) -> Value {
        let store = store_with("user-1", "t1", fields).await;
        let session = open_thread(&store, "user-1", "t1").await;
        as_json(session.replay("r1").unwrap())
    }

    #[tokio::test]
    async fn test_full_snapshot_replays_state_messages_and_interrupts() {
        let events = replay(&json!({
            "messages": hello(),
            "state": {"counter": 1},
            "interrupt": [{"id": "int-1", "type": "approval"}],
        }))
        .await;
        let names = [
            "RUN_STARTED",
            "STATE_SNAPSHOT",
            "MESSAGES_SNAPSHOT",
            "RUN_FINISHED",
        ];
        assert_eq!(types(&events), names);
        assert_eq!(events[0]["runId"], "r1");
        assert_eq!(events[0]["threadId"], "t1");
        assert_eq!(events[1]["snapshot"], json!({"counter": 1}));
        assert_eq!(each(&events[2]["messages"], "id"), json!(["m1"]));
        assert_eq!(events[3]["outcome"]["type"], "interrupt");
    }

    #[tokio::test]
    async fn test_no_stored_snapshot_replays_empty_run() {
        let session = open_thread(&Arc::default(), "user-1", "t1").await;
        let events = as_json(session.replay("r1").unwrap());
        assert_eq!(types(&events), ["RUN_STARTED", "RUN_FINISHED"]);
    }

    #[tokio::test]
    async fn test_snapshot_without_state_or_interrupts_replays_messages_only() {
        let events = replay(&json!({"messages": hello()})).await;
        assert_eq!(
            types(&events),
            ["RUN_STARTED", "MESSAGES_SNAPSHOT", "RUN_FINISHED"]
        );
    }

    #[tokio::test]
    async fn test_hydration_projects_private_mcp_host_payload() {
        let host = r#"{"structuredContent":{"widget":"host"}}"#;
        let events = replay(&json!({"messages": [{
            "id": "result",
            "role": "tool",
            "toolCallId": "mcp-call",
            "content": "Model summary",
            MCP_RESULT: true,
            HOST_PAYLOAD: host,
            MODEL_CONTENT: [{"type": "text", "text": "Model summary"}],
        }]}))
        .await;
        let shown = &events[1]["messages"][0];
        assert_eq!(shown["content"], host);
        assert!(!has(shown, HOST_PAYLOAD));
    }
}

mod test_rebind_thread_id {
    use super::*;

    #[tokio::test]
    async fn test_save_uses_rebound_thread_id() {
        let store = Arc::default();
        let mut session = open_thread(&store, "user-1", "generated-thread").await;
        session.set_thread("provider-thread");
        session.save(snapshot(&json!({"messages": hello()}))).await;
        assert!(kept(&*store, "user-1", "generated-thread").await.is_null());
        assert!(!kept(&*store, "user-1", "provider-thread").await.is_null());
    }
}

mod test_effective_state {
    use super::*;

    fn state(session: &ThreadSession, request: Option<&Value>, defaults: Option<&Value>) -> Value {
        let (request, defaults) = (request.map(object), defaults.map(object));
        session.state(request.as_ref(), defaults.as_ref()).into()
    }

    #[tokio::test]
    async fn test_request_overlays_stored_and_defaults_fill_missing() {
        let fields = json!({"state": {"a": "stored", "b": "stored"}});
        let store = store_with("user-1", "t1", &fields).await;
        let session = open_thread(&store, "user-1", "t1").await;
        let state = state(
            &session,
            Some(&json!({"b": "request", "c": "request"})),
            Some(&json!({"a": "default", "c": "default", "d": "default"})),
        );
        assert_eq!(
            state,
            json!({"a": "stored", "b": "request", "c": "request", "d": "default"})
        );
    }

    #[tokio::test]
    async fn test_disabled_session_uses_request_and_defaults_only() {
        let session = closed(None, None).await;
        let state = state(
            &session,
            Some(&json!({"a": "request"})),
            Some(&json!({"a": "default", "b": "default"})),
        );
        assert_eq!(state, json!({"a": "request", "b": "default"}));
    }
}

mod test_resume_seeded_messages {
    use super::*;

    #[tokio::test]
    async fn test_prepends_stored_messages_to_incoming() {
        let store = store_with("user-1", "t1", &json!({"messages": hello()})).await;
        let session = open_thread(&store, "user-1", "t1").await;
        let sent = json!([{"id": "m2", "role": "tool", "content": "approved"}]);
        let all = Value::from_iter(session.with_history(objects(&sent)));
        assert_eq!(each(&all, "id"), json!(["m1", "m2"]));
    }

    #[tokio::test]
    async fn test_replayed_transcript_uses_reconstructor_not_blind_prepend() {
        let stored = json!([
            {"id": "u1", "role": "user", "content": "please run the tool"},
            {
                "id": "a1",
                "role": "assistant",
                "content": "",
                "toolCalls": [
                    {"id": "c1", "type": "function", "function": {"name": "needs_approval", "arguments": "{}"}}
                ],
            },
        ]);
        let answer = json!([{"id": "u2", "role": "user", "content": "approved"}]);
        let interrupts = json!([{"interruptId": "int-1"}]);
        let joined = extend_history(
            objects(&stored),
            objects(&chain(&[&stored, &answer])),
            &objects(&interrupts),
        );
        let joined: Value = joined.unwrap().into_iter().map(|it| it.message).collect();
        assert_eq!(each(&joined, "id"), json!(["u1", "a1", "u2"]));

        let fields = json!({"messages": stored, "interrupt": interrupts});
        let store = store_with("user-1", "t-replay", &fields).await;
        let session = open_thread(&store, "user-1", "t-replay").await;
        let all = Value::from_iter(session.with_history(objects(&answer)));
        assert_eq!(each(&all, "id"), json!(["u1", "a1", "u2"]));
    }

    #[tokio::test]
    async fn test_without_stored_snapshot_returns_incoming_unchanged() {
        let session = closed(None, None).await;
        let sent = json!([{"id": "m2", "role": "user", "content": "hello"}]);
        assert_eq!(Value::from_iter(session.with_history(objects(&sent))), sent);
    }
}

mod test_save {
    use super::*;

    #[tokio::test]
    async fn test_save_persists_full_snapshot() {
        let store = Arc::default();
        let session = open_thread(&store, "user-1", "t1").await;
        let fields = json!({
            "messages": hello(),
            "state": {"counter": 2},
            "interrupt": [{"id": "int-1"}],
            "session_state": {"provider": {"k": "v"}},
        });
        session.save(snapshot(&fields)).await;
        assert_eq!(kept(&*store, "user-1", "t1").await, fields);
    }

    #[tokio::test]
    async fn test_save_on_disabled_session_is_a_noop() {
        let store = Arc::new(MemorySnapshots::new());
        let shared: Arc<dyn SnapshotStore> = Arc::<MemorySnapshots>::clone(&store);
        let session = closed(Some(shared), None).await;
        session
            .save(snapshot(&json!({"messages": [{"id": "m1"}]})))
            .await;
        assert!(kept(&*store, "unused", "t1").await.is_null());
    }

    #[tokio::test]
    async fn test_store_failure_is_swallowed_and_logged() {
        let session = closed(Some(Arc::new(FailingStore)), Some("user-1")).await;
        let empty = snapshot(&json!({}));
        // The store answers at once, so one poll does all the work.
        let ((), lines) = logs_of(|| session.save(empty).now_or_never().expect("no wait"));
        let lines = lines.join("\n");
        assert!(lines.contains("keeping previous snapshot"), "{lines}");
    }
}

mod test_clear_interrupts {
    use super::*;

    #[tokio::test]
    async fn test_clears_only_matching_interrupt_ids() {
        let fields = json!({"messages": hello(), "interrupt": [{"id": "int-1"}, {"id": "int-2"}]});
        let store = store_with("user-1", "t1", &fields).await;
        let mut session = open_thread(&store, "user-1", "t1").await;
        let ids = BTreeSet::from(["int-1".to_owned()]);
        session.clear_interrupts(Some(&ids)).await;
        let saved = kept(&*store, "user-1", "t1").await;
        assert_eq!(saved["interrupt"], json!([{"id": "int-2"}]));
    }

    #[tokio::test]
    async fn test_clears_all_interrupts_when_ids_omitted() {
        let store = store_with("user-1", "t1", &json!({"interrupt": [{"id": "int-1"}]})).await;
        let mut session = open_thread(&store, "user-1", "t1").await;
        session.clear_interrupts(None).await;
        assert!(kept(&*store, "user-1", "t1").await["interrupt"].is_null());
    }

    #[tokio::test]
    async fn test_disabled_session_clear_is_a_noop() {
        let mut session = closed(None, None).await;
        session
            .clear_interrupts(Some(&BTreeSet::from(["int-1".to_owned()])))
            .await;
        assert!(session.stored().is_none());
    }
}
