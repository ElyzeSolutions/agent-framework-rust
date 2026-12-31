//! One person never reaches the answers of another one, an answer to a question counts one time, and only a finished model may call a
//! tool.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{MemoryStateStores, StateStores};
use agent_framework_foundry_hosting_responses::{
    HistorySource, MemoryResponses, ResponseStore, ResponsesHost,
};
use agent_framework_testkit::{FakeClient, Reply as Said, in_time, tool, update};
use axum::body::Body;
use serde_json::json;

use crate::support::approvals::{Guarded, decide};
use crate::support::models::{kept, shared};
use crate::support::reply::read;
use crate::support::{Caller, call, host_of, hosted};

/// In an answer that ended well, and in its finished items.
const DONE: &str = "\"status\":\"completed\"";

/// Hosts with the same stores, as two containers have them.
struct Shared {
    guarded: Guarded,
    state: Arc<dyn StateStores>,
    store: Arc<dyn ResponseStore>,
}

impl Shared {
    fn new(paths: &[&str]) -> Self {
        Self {
            guarded: Guarded::new(paths),
            state: Arc::new(MemoryStateStores::default()),
            store: Arc::new(MemoryResponses::default()),
        }
    }

    fn host(&self) -> ResponsesHost {
        ResponsesHost::new(shared(self.guarded.agent.clone()))
            .state(Arc::clone(&self.state))
            .responses(Arc::clone(&self.store))
    }

    fn caller(&self, sandbox: &str, user: &str) -> Caller {
        Caller::new(self.host(), hosted(sandbox))
            .as_user(user)
            .with_header("x-agent-foundry-call-id", "call-1")
    }
}

/// What a stranger writes into a body says nothing about who they are.
#[tokio::test]
async fn a_stranger_finds_nothing_and_changes_nothing() {
    let all = Shared::new(&["/safe"]);
    let owner = all.caller("sandbox-1", "user-1");
    let first = owner.say("Hello", false).await;
    first.complete();
    let path = format!("/responses/{}", first.id());
    let yes = decide(&first.question(), true);
    // The second one reaches another container with the same stores.
    let strangers = [owner.as_user("user-2"), all.caller("sandbox-1", "user-2")];
    for stranger in strangers {
        for (method, path) in [
            ("GET", path.clone()),
            ("GET", format!("{path}?stream=true")),
            ("GET", format!("{path}/input_items")),
            ("POST", format!("{path}/cancel")),
            ("DELETE", path.clone()),
        ] {
            let reply = read(stranger.ask(method, &path, Body::empty()).await).await;
            assert_eq!(reply.status.as_u16(), 404, "{method} {path}: {reply:?}");
            assert!(!reply.body.contains("user-1"), "{reply:?}");
        }
        for is_stream in [false, true] {
            let more = json!({
                "previous_response_id": first.id(),
                "user": "user-1",
                "metadata": {"user_id": "user-1", "x-agent-user-id": "user-1"},
            });
            let said = stranger.say_with("What did I say?", is_stream, more.clone());
            let said = said.await;
            let answered = stranger.items(vec![yes.clone()], is_stream, more).await;
            for reply in [said, answered] {
                assert!(!reply.body.contains("Hello"), "{reply:?}");
                assert!(!reply.body.contains(DONE), "{reply:?}");
            }
        }
        all.guarded.assert_ran(&[], 1);
    }
    owner.reply_to(&first, vec![yes], false).await.complete();
    all.guarded.assert_ran(&["/safe"], 2);
}

/// The answers belong to the person, and the sessions with the open questions also to the sandbox.
#[tokio::test]
async fn another_sandbox_cannot_answer_a_question() {
    let all = Shared::new(&["/safe"]);
    let owner = all.caller("sandbox-1", "user-1");
    let first = owner.say("Hello", false).await;
    let yes = decide(&first.question(), true);
    let other = all.caller("sandbox-2", "user-1");
    let reply = other.reply_to(&first, vec![yes.clone()], false).await;
    assert!(!reply.body.contains(DONE), "{reply:?}");
    all.guarded.assert_ran(&[], 1);
    owner.reply_to(&first, vec![yes], false).await.complete();
    all.guarded.assert_ran(&["/safe"], 2);
}

/// The person presses two times, or two windows send the same answer. It goes to one container or to two.
#[tokio::test]
async fn two_equal_answers_at_the_same_time_run_the_tool_once() {
    for other_container in [false, true] {
        let all = Shared::new(&["/safe"]);
        let one = all.caller("sandbox-1", "user-1");
        let other = if other_container {
            all.caller("sandbox-1", "user-1")
        } else {
            one.clone()
        };
        let first = one.say("Hello", false).await;
        let yes = vec![decide(&first.question(), true)];
        let (left, right) = in_time(async {
            tokio::join!(
                one.reply_to(&first, yes.clone(), false),
                other.reply_to(&first, yes.clone(), false),
            )
        })
        .await;
        let is_done = [&left, &right].map(|reply| reply.body.contains(DONE));
        assert!(is_done[0] != is_done[1], "{left:?} {right:?}");
        all.guarded.assert_ran(&["/safe"], 2);
    }
}

/// The question of one conversation has no answer in another one of the same person.
#[tokio::test]
async fn an_answer_does_not_count_in_another_conversation() {
    let guarded = Guarded::new(&["/safe"]);
    let (host, _) = kept(guarded.agent.clone(), HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    let other = caller.say("Something else", false).await;
    other.complete();
    let yes = decide(&first.question(), true);
    let reply = caller.reply_to(&other, vec![yes.clone()], false).await;
    assert!(!reply.body.contains(DONE), "{reply:?}");
    // Without a conversation, the same.
    let alone = caller.items(vec![yes.clone()], false, json!({})).await;
    assert!(!alone.body.contains(DONE), "{alone:?}");
    guarded.assert_ran(&[], 2);
    caller.reply_to(&first, vec![yes], false).await.complete();
    guarded.assert_ran(&["/safe"], 3);
}

/// The model said a whole call, and its connection broke before the end of the message.
#[tokio::test]
async fn a_call_of_a_broken_answer_does_not_run() {
    for is_stream in [false, true] {
        let runs = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&runs);
        let delete = tool("delete_file", &["path"], move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            "deleted".to_owned()
        });
        let said = update(vec![call("c1", "delete_file", json!({"path": "/safe"}))]);
        let error = Error::new(ErrorKind::ChatClientInvalidResponse, "secret of the model");
        let client = FakeClient::new([Said::Broken(vec![said], error)]);
        let agent = ChatAgent::builder(client).tools([delete]).build().unwrap();
        let caller = Caller::local(host_of(shared(agent)));
        let reply = caller.say("Hello", is_stream).await;
        assert_eq!(reply.answer()["status"], "failed", "{reply:?}");
        assert!(!reply.body.contains("secret"), "{reply:?}");
        assert_eq!(runs.load(Ordering::SeqCst), 0);
    }
}
