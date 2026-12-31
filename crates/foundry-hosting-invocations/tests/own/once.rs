//! A tool runs one time, and only for a call that is complete.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, SET_BY_THE_PROGRAM};
use agent_framework_foundry_hosting::MemoryStateStores;
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use serde_json::json;
use tokio::sync::Semaphore;

use super::container;
use crate::support::tools::{Executed, agent, call, careful, script};
use crate::support::{Caller, until};

/// A tool that counts its starts and then waits for a sign.
#[derive(Clone)]
struct Slow {
    started: Arc<AtomicUsize>,
    go: Arc<Semaphore>,
}

impl Slow {
    fn new() -> Self {
        Self {
            started: Arc::default(),
            go: Arc::new(Semaphore::new(0)),
        }
    }

    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    fn tool(&self) -> Tool {
        let this = self.clone();
        let schema = json!({"type": "object", "properties": {}});
        let tool = Tool::with_schema("pay", "", schema, move |_: JsonMap, _| {
            let this = this.clone();
            async move {
                this.started.fetch_add(1, Ordering::SeqCst);
                this.go.acquire().await.unwrap().forget();
                "paid".to_owned()
            }
        });
        tool.needs_approval()
    }
}

fn paying() -> FakeClient {
    let pay = vec![Content::function_call("call-1", "pay", "{}")];
    script([pay, vec![Content::text("Paid.")]])
}

/// The first container works on the answer, or it died in the middle of it. The saved session does not take the answer again.
#[tokio::test]
async fn an_answer_counts_one_time_in_all_containers() {
    for is_stream in [false, true] {
        let (slow, state) = (Slow::new(), MemoryStateStores::new());
        let new = |client: &FakeClient| {
            let host = container(agent(client, vec![slow.tool()]), &state);
            Caller::hosted(host).with_session("sandbox-1")
        };
        let client = paying();
        let first = new(&client);
        let paused = first.say("pay", is_stream).await;
        let working = {
            let (first, paused) = (first.clone(), paused.clone());
            tokio::spawn(async move { first.decide(&paused, true, is_stream).await })
        };
        until(|| slow.started() == 1).await;
        let other = FakeClient::new([say("unused")]);
        let second = new(&other).decide(&paused, true, is_stream).await;
        assert_eq!(second.failure().1, "invalid_agent_turn");
        assert_eq!((slow.started(), other.calls()), (1, 0));
        slow.go.add_permits(1);
        let done = in_time(working).await.unwrap();
        assert_eq!(done.text(), "Paid.");
        assert_eq!(slow.started(), 1);
    }
}

/// Two containers that read the same open question at the same time. Only one of them can close it.
#[tokio::test]
async fn two_answers_at_the_same_time_run_one_tool() {
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let new = |client: &FakeClient| {
        let agent = agent(client, vec![careful("delete_file", &executed)]);
        Caller::hosted(container(agent, &state)).with_session("sandbox-1")
    };
    let model = || {
        let first = vec![call("delete_file", "call-1", "/tmp/a")];
        script([first, vec![Content::text("Deleted.")]])
    };
    let paused = new(&model()).say("delete", false).await;
    let after = || script([vec![Content::text("Deleted.")]]);
    let (one, two) = (new(&after()), new(&after()));
    let (one, two) = tokio::join!(
        one.decide(&paused, true, false),
        two.decide(&paused, true, false)
    );
    let worked = [&one, &two]
        .iter()
        .filter(|reply| reply.status == 200)
        .count();
    assert_eq!((worked, executed.all().len()), (1, 1));
    let lost = if one.status == 200 { two } else { one };
    assert_eq!(lost.status, 409);
}

/// The person stops to read while the approved tool works.
#[tokio::test]
async fn a_caller_that_leaves_in_a_tool_cannot_approve_it_again() {
    let (slow, state) = (Slow::new(), MemoryStateStores::new());
    let client = paying();
    let caller = Caller::local(container(agent(&client, vec![slow.tool()]), &state));
    let paused = caller.say("pay", false).await;
    let leaving = {
        let (caller, paused) = (caller.clone(), paused.clone());
        tokio::spawn(async move { caller.decide(&paused, true, false).await })
    };
    until(|| slow.started() == 1).await;
    leaving.abort();
    let again = in_time(async {
        loop {
            let reply = caller.decide(&paused, true, false).await;
            if reply.failure().1 != "conversation_locked" {
                return reply;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert_eq!(again.await.failure().1, "invalid_agent_turn");
    assert_eq!(slow.started(), 1);
    // The conversation goes on.
    assert_eq!(caller.say("hello", false).await.status, 200);
    assert_eq!(slow.started(), 1);
}

/// The call is complete, but the model never says that its answer is. Then the connection breaks, or the caller leaves.
#[tokio::test]
async fn a_call_of_a_broken_answer_never_runs() {
    let call = || vec![update(vec![Content::function_call("call-1", "pay", "{}")])];
    let broken = Error::new(ErrorKind::ChatClient, "the connection broke");
    for reply in [Reply::Broken(call(), broken), Reply::Silent(call())] {
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        let pay = agent_framework_testkit::tool("pay", &[], move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            "paid".to_owned()
        });
        let is_silent = matches!(reply, Reply::Silent(_));
        let client = FakeClient::new([reply, say("Hello.").into()]);
        let state = MemoryStateStores::new();
        let caller = Caller::local(container(agent(&client, vec![pay]), &state));
        if is_silent {
            let leaving = caller.clone();
            let leaving = tokio::spawn(async move { leaving.say("pay", true).await });
            until(|| client.calls() == 1).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            leaving.abort();
            until(|| client.open_requests() == 0).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        } else {
            caller.say("pay", true).await.assert_broken();
        }
        // The saved state is complete, so the next turn works.
        assert_eq!(caller.say("hello", true).await.text(), "Hello.");
        assert_eq!(ran.load(Ordering::SeqCst), 0);
    }
}

/// The program sets the value of an argument. The person sees this, and not the value of the model. The recorded call runs.
#[tokio::test]
async fn a_person_sees_what_the_program_sets() {
    for is_stream in [false, true] {
        let (executed, state) = (Executed::default(), MemoryStateStores::new());
        let tool = careful("delete_file", &executed);
        let tool = tool.change(|spec| spec.forced_arguments = ["path".to_owned()].into());
        let first = vec![call("delete_file", "call-1", "/tmp/a")];
        let client = script([first, vec![Content::text("Deleted.")]]);
        let caller = Caller::hosted(container(agent(&client, vec![tool]), &state));
        let caller = caller.with_session("sandbox-1");
        let paused = caller.say("delete", is_stream).await;
        let shown = paused.requests()[0].to_string();
        assert!(shown.contains(SET_BY_THE_PROGRAM), "{shown}");
        assert!(!shown.contains("/tmp/a"), "{shown}");
        assert_eq!(
            caller.decide(&paused, true, is_stream).await.text(),
            "Deleted."
        );
        assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
    }
}
