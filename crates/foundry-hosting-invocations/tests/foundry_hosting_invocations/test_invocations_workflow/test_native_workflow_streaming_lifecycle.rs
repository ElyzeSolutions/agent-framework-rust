//! The end of a stream, also when nobody reads it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Content;
use agent_framework_foundry_hosting::{HostConfig, StoreErrorKind};
use agent_framework_testkit::{FakeClient, Reply, update};
use agent_framework_workflows::{AgentExecutor, Context, Executor, Workflow};
use serde_json::json;

use super::{call, text, ticket, with_agent};
use crate::support::flows::{Notes, decide_all, flow, host, reviews, text_turn, ticket_turn};
use crate::support::states::States;
use crate::support::{Caller, Reader, events, local, until};

#[tokio::test]
async fn test_final_head_cas_failure_never_publishes_pending_authority_or_success() {
    for is_stream in [false, true] {
        let (states, replies) = (States::default(), Notes::default());
        // Another request changed the head meanwhile.
        states.fail_put(|key, value| {
            let is_last = key.starts_with("lineage-") && value["response_id"].is_null();
            is_last.then_some(StoreErrorKind::Changed)
        });
        let own = replies.clone();
        let make = move || reviews(&Notes::default(), &own);
        let caller = Caller::local(host(&states, make, ticket_turn));
        let reply = caller.send(&ticket("T-1", is_stream)).await;
        assert_eq!(reply.status, if is_stream { 200 } else { 409 });
        reply.assert_only(409, "workflow_conflict");
        assert_eq!(replies.all().len(), 0);
    }
}

#[tokio::test]
async fn test_same_call_replays_complete_committed_pending_batch_after_first_frame_disconnect() {
    let (states, starts, replies) = (States::default(), Notes::default(), Notes::default());
    // Each request finds a new container.
    let caller = |session: &str, call: &str| {
        let (starts, replies) = (starts.clone(), replies.clone());
        let make = move || reviews(&starts, &replies);
        let caller = Caller::hosted(host(&states, make, ticket_turn));
        caller.with_session(session).as_user("user-a", call)
    };
    let pending = caller("session", "pending-call");
    let mut reader = Reader::new(pending.open(&ticket("T-1", true)).await);
    let first = events(&reader.next().await.unwrap());
    drop(reader);
    assert_eq!(first[0].0, "request_info");
    assert_eq!(starts.all(), ["T-1"]);
    let before = states.find("lineage-").await;

    let again = caller("session", "pending-call");
    let complete = again.send(&ticket("T-1", false)).await.frames();
    assert_eq!(complete.len(), 2);
    assert_eq!(complete[0]["request_id"], first[0].1["request_id"]);
    let who = complete.iter().map(|frame| &frame["data"]["reviewer"]);
    assert!(who.eq(["support", "security"]));
    let again = caller("session", "pending-call");
    assert_eq!(again.send(&ticket("T-1", true)).await.frames(), complete);
    assert_eq!(starts.all(), ["T-1"]);
    assert_eq!(states.find("lineage-").await, before);

    let other = caller("session", "different-call");
    let reply = other.send(&ticket("T-1", false)).await;
    reply.assert_only(409, "invalid_workflow_turn");
    assert_eq!(starts.all(), ["T-1"]);

    let elsewhere = caller("other-session", "pending-call");
    let asked = elsewhere.send(&ticket("T-1", false)).await.frames();
    assert_eq!(asked.len(), 2);
    assert_ne!(asked[0]["request_id"], complete[0]["request_id"]);
    assert_eq!(starts.all(), ["T-1", "T-1"]);

    let reply = caller("session", "reply-call");
    let reply = reply.send(&decide_all(&complete, true, false)).await;
    assert_eq!(reply.outputs().len(), 2);
    let mut seen = replies.all();
    seen.sort();
    assert_eq!(seen, ["security:true", "support:true"]);
}

/// Counts when an executor ends.
struct Ended(Arc<AtomicUsize>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn idle(is_silent: bool, ended: &Arc<AtomicUsize>) -> Workflow {
    let ended = Arc::clone(ended);
    let wait = move |_: String, ctx: Context<(), String>| {
        let ended = Ended(Arc::clone(&ended));
        async move {
            let _ended = ended;
            if !is_silent {
                ctx.output("first".to_owned());
            }
            std::future::pending::<()>().await;
            Ok(())
        }
    };
    flow("idle", &Executor::function("start", wait).unwrap())
}

#[tokio::test]
async fn test_sdk_disconnect_closes_core_stream_without_success() {
    for is_silent in [false, true] {
        for has_agent in [false, true] {
            let (states, ended) = (States::default(), Arc::new(AtomicUsize::new(0)));
            let first = (!is_silent).then(|| update(vec![Content::text("first")]));
            let client = FakeClient::new([Reply::Silent(first.into_iter().collect())]);
            let host = if has_agent {
                let client = client.clone();
                with_agent(&states, move || {
                    let agent = ChatAgent::builder(client.clone()).name("agent");
                    let agent = AgentExecutor::new(Arc::new(agent.build().unwrap()));
                    flow("idle", &agent.build().unwrap())
                })
            } else {
                let ended = Arc::clone(&ended);
                host(&states, move || idle(is_silent, &ended), text_turn)
            };
            let config = HostConfig {
                silence: is_silent.then_some(Duration::from_millis(20)),
                ..local()
            };
            let caller = Caller::new(host, config);
            let trusted = call(&caller, "trusted-call");
            let mut reader = Reader::new(trusted.open(&text(true)).await);
            let part = reader.next().await.unwrap();
            assert_eq!(part.starts_with(':'), is_silent, "{part}");
            assert!(is_silent || part.starts_with("event: output"), "{part}");
            until(|| !has_agent || client.open_requests() == 1).await;
            drop(reader);
            let blocked =
                async || states.status("trusted-call").await.as_deref() == Some("blocked");
            agent_framework_testkit::in_time(async {
                while !blocked().await {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            })
            .await;
            assert_eq!(client.open_requests(), 0);
            assert_eq!(ended.load(Ordering::SeqCst), usize::from(!has_agent));
            // The session is free, and its conversation has ended.
            let turns = async || call(&caller, "next").send(&text(false)).await;
            agent_framework_testkit::in_time(async {
                while turns().await.failure().1 != "workflow_blocked" {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            })
            .await;
        }
    }
}

#[tokio::test]
async fn test_json_and_sse_use_the_real_invocations_asgi_route() {
    let make = || crate::support::flows::tickets(&Notes::default());
    let caller = Caller::local(host(&States::default(), make, ticket_turn));
    let first = caller.without_session();
    let first = first.send(&json!({"ticket_id": "T-1"})).await;
    assert_eq!(first.headers["content-type"], "application/json");
    assert_eq!(first.outputs()[0]["turn"], 1);
    let session = first.headers["x-agent-session-id"].to_str().unwrap();
    let second = caller.with_session(session);
    let second = second.send(&ticket("T-2", true)).await;
    assert!(second.is_stream());
    assert_eq!(second.outputs()[0]["turn"], 2);
    let end = second.events().pop().unwrap();
    assert_eq!(end, crate::support::done(session));
}
