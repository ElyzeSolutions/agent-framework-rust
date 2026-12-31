//! The labels and the policy as middleware of the agent, without the provider.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::ThreadSnapshot;
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, BoxFuture, ContextProvider, MiddlewareSet, RunRequest, Tool,
    Turn,
};
use agent_framework_security::{LabelTracker, PolicyEnforcer};
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::{Value, json};

use crate::support::*;

const DEFAULT_KEY: &str = "__agent_framework_fides_security__";
const KEYS: [Option<&str>; 2] = [None, Some("custom_security_state")];

/// Somebody around the agent who tells which keys belong to it.
struct Forwarding(ChatAgent);

impl Agent for Forwarding {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn tools(&self) -> Vec<Tool> {
        self.0.tools()
    }

    fn approval_keys(&self) -> Vec<String> {
        self.0.approval_keys()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.0.respond(request)
    }
}

/// Remembers the state of the session at the start of each run.
#[derive(Clone, Default)]
struct Watch(Arc<Mutex<Vec<Value>>>);

impl ContextProvider for Watch {
    fn id(&self) -> &'static str {
        "watch"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let state = turn.session.state().expect("JSON");
        self.0.lock().unwrap().push(json!(state));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// `_build_standalone_fides_endpoint`: the policy blocks `guarded_action` when `fetch_external` ran.
struct Standalone {
    host: Host,
    ran: Ran,
    watch: Watch,
    key: &'static str,
}

fn model() -> Reply {
    Reply::decide(|request| {
        let (place, text) = asked(request);
        let mut after = request.messages.visible().skip(place + 1);
        if after.any(|it| {
            it.contents
                .iter()
                .any(|it| it.as_function_result().is_some())
        }) {
            return say("done").into();
        }
        let name = if text == "taint" {
            "fetch_external"
        } else {
            "guarded_action"
        };
        calls(vec![wants(name, &format!("call-{place}"))])
    })
}

impl Standalone {
    fn new(key: Option<&'static str>, is_wrapped: bool) -> Self {
        let (ran, watch) = (Ran::default(), Watch::default());
        let mut tracker = LabelTracker::new().show_untrusted();
        let mut policy = PolicyEnforcer::new().allow_untrusted(["fetch_external"]);
        if let Some(key) = key {
            tracker = tracker.session_key(key);
            policy = policy.session_key(key);
        }
        let fetch = agent_framework_testkit::tool("fetch_external", &[], |_| {
            "untrusted content".to_owned()
        });
        let guarded = ran.tool("guarded_action", &[], "guarded result");
        let agent = ChatAgent::builder(FakeClient::new((0..8).map(|_| model())))
            .tools(vec![fetch, guarded])
            .middleware(MiddlewareSet::new().with_tool(tracker).with_tool(policy))
            .provider(watch.clone());
        let agent = agent.build().unwrap();
        let thread = "thread-fides-state";
        let host = if is_wrapped {
            Host::new(Forwarding(agent), thread)
        } else {
            Host::new(agent, thread)
        };
        Self {
            host,
            ran,
            watch,
            key: key.unwrap_or(DEFAULT_KEY),
        }
    }

    /// `_post_standalone_fides_turn`
    async fn turn(&self, text: &str, state: Option<&Value>) -> bool {
        let mut fields = json!({"messages": [{"role": "user", "content": text}]});
        if let Some(state) = state {
            fields["state"] = state.clone();
        }
        is_violation(&self.host.ask(&fields).await)
    }

    async fn is_untrusted(&self) {
        assert_eq!(self.host.label_at(self.key).await.0, "untrusted");
    }
}

// In Rust a model client has no middleware for tools, so nobody can put the labels there.
#[tokio::test]
async fn test_endpoint_standalone_fides_state_remains_server_owned() {
    for key in KEYS {
        for is_wrapped in [false, true] {
            for from_snapshot in [false, true] {
                let it = Standalone::new(key, is_wrapped);
                let shared = json!({
                    it.key: {"context_label": TRUSTED_PUBLIC},
                    "client_value": "available",
                });
                assert!(!it.turn("taint", None).await);
                if from_snapshot {
                    let state = object(&shared);
                    it.host.edit(|stored| stored.state = Some(state)).await;
                }
                let sent = (!from_snapshot).then_some(&shared);
                assert!(it.turn("act", sent).await);
                assert!(it.turn("act", None).await);
                assert_eq!(it.ran.all(), [""; 0]);
                let seen = it.watch.0.lock().unwrap().last().unwrap().clone();
                assert_eq!(seen["client_value"], "available");
                let state = it.host.stored().await.state.unwrap();
                assert_eq!(state["client_value"], "available");
                it.is_untrusted().await;
            }
        }
    }
}

#[tokio::test]
async fn test_endpoint_standalone_fides_continuation_persists_without_client_state() {
    for key in KEYS {
        let it = Standalone::new(key, false);
        it.turn("taint", None).await;
        assert!(it.turn("act", None).await);
        assert_eq!(it.ran.all(), [""; 0]);
        it.is_untrusted().await;
        let state = it.host.stored().await.state.unwrap_or_default();
        assert!(!state.contains_key(it.key));
    }
}

#[tokio::test]
async fn test_endpoint_standalone_fides_malformed_shared_state_is_inert() {
    for forged in [
        json!("not-a-dict"),
        json!({}),
        json!({"scope_id": "another-scope"}),
        json!({"context_label": "{not json"}),
        json!({"context_label": {"integrity": "trusted", "confidentiality": "public"}}),
    ] {
        let it = Standalone::new(None, false);
        it.turn("taint", None).await;
        assert!(it.turn("act", Some(&json!({DEFAULT_KEY: forged}))).await);
        assert!(it.turn("act", None).await);
        assert_eq!(it.ran.all(), [""; 0]);
    }
}

#[tokio::test]
async fn test_endpoint_standalone_fides_poisoned_snapshot_state_does_not_reset_enforcement() {
    let it = Standalone::new(None, false);
    let state = object(&json!({DEFAULT_KEY: {"context_label": TRUSTED_PUBLIC}}));
    let poisoned = ThreadSnapshot {
        state: Some(state),
        ..ThreadSnapshot::default()
    };
    it.host.keep(poisoned).await;
    it.turn("taint", None).await;
    assert!(it.turn("act", None).await);
    assert_eq!(it.ran.all(), [""; 0]);
}
