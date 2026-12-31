//! A tool runs one time, and only for a call that is complete.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, SET_BY_THE_PROGRAM};
use agent_framework_foundry_hosting::MemoryStateStores;
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use serde_json::json;
use tokio::sync::Semaphore;

use super::container;
use crate::support::sessions::until;
use crate::support::tools::{Executed, agent, call, careful, script};
use crate::support::{Caller, beside, decide, message, on, request_ids, state, text};

/// A tool that counts its starts and then waits for a sign.
#[derive(Clone)]
pub(super) struct Slow {
    started: Arc<AtomicUsize>,
    pub(super) go: Arc<Semaphore>,
}

impl Slow {
    pub(super) fn new() -> Self {
        Self {
            started: Arc::default(),
            go: Arc::new(Semaphore::new(0)),
        }
    }

    pub(super) fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    pub(super) fn tool(&self) -> Tool {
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

pub(super) fn paying() -> FakeClient {
    let pay = vec![Content::function_call("call-1", "pay", "{}")];
    script([pay, vec![Content::text("Paid.")]])
}

/// The first container works on the answer, or it died in the middle of it. No other one takes the answer again, also not with a
/// new task of the same conversation.
#[tokio::test]
async fn an_answer_counts_one_time_in_all_containers() {
    let (slow, state) = (Slow::new(), MemoryStateStores::new());
    let first = container(agent(&paying(), vec![slow.tool()]), &state);
    let task = first.send(text("pay")).await;
    let reply = on(&task, decide(&request_ids(&task), true));
    let started = first.begin(reply.clone()).await;
    until(|| slow.started() == 1).await;
    let other = FakeClient::new([say("unused")]);
    let second = container(agent(&other, vec![slow.tool()]), &state);
    let (_, reason) = second.refused(reply.clone()).await;
    assert_eq!(
        reason,
        "This task is still running and cannot be continued."
    );
    // The saved session has no question that this answer fits to.
    let sneaky = beside(&task, message(reply["parts"][0].clone()));
    assert!(second.refused(sneaky).await.1.contains("modes"));
    assert_eq!((slow.started(), other.calls()), (1, 0));
    slow.go.add_permits(1);
    first.until_state(&started, "TASK_STATE_COMPLETED").await;
    assert_eq!(slow.started(), 1);
    // The end of a task is final.
    second.refused(reply).await;
    assert_eq!(slow.started(), 1);
}

/// Two containers that read the same open question at the same time. Only one of them can claim the task.
#[tokio::test]
async fn two_answers_at_the_same_time_run_one_tool() {
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let new = |client: &FakeClient| -> Caller {
        container(
            agent(client, vec![careful("delete_file", &executed)]),
            &state,
        )
    };
    let first = script([vec![call("delete_file", "call-1", "/tmp/a")]]);
    let task = new(&first).send(text("delete")).await;
    let reply = on(&task, decide(&request_ids(&task), true));
    let after = || script([vec![Content::text("Deleted.")]]);
    let params = json!({"message": reply});
    let (one, two) = (new(&after()), new(&after()));
    let (one, two) = tokio::join!(
        one.call("SendMessage", params.clone()),
        two.call("SendMessage", params)
    );
    let worked = [&one, &two]
        .iter()
        .filter(|answer| answer.get("result").is_some())
        .count();
    assert_eq!((worked, executed.all().len()), (1, 1), "{one} {two}");
    let done = new(&after()).get(&task).await;
    assert_eq!(crate::support::state(&done), "TASK_STATE_COMPLETED");
}

/// The process ended in the middle of the approved tool. The conversation goes on with a new task, and the tool does not run again.
#[tokio::test]
async fn after_a_crash_the_conversation_goes_on_without_the_tool() {
    let (slow, state) = (Slow::new(), MemoryStateStores::new());
    let first = container(agent(&paying(), vec![slow.tool()]), &state);
    let task = first.send(text("pay")).await;
    let ids = request_ids(&task);
    first.begin(on(&task, decide(&ids, true))).await;
    until(|| slow.started() == 1).await;
    // The first container never finishes.
    let client = script([vec![Content::text("Hello again.")]]);
    let second = container(agent(&client, vec![slow.tool()]), &state);
    let next = second.send(beside(&task, text("hello?"))).await;
    assert_eq!(crate::support::state(&next), "TASK_STATE_COMPLETED");
    assert_eq!(slow.started(), 1);
    let (_, reason) = second.refused(on(&task, decide(&ids, true))).await;
    assert!(reason.contains("still running"), "{reason}");
}

/// The call is complete, but the model never says that its answer is. Then the connection breaks.
#[tokio::test]
async fn a_call_of_a_broken_answer_never_runs() {
    let ran = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&ran);
    let pay = agent_framework_testkit::tool("pay", &[], move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        "paid".to_owned()
    });
    let call = vec![update(vec![Content::function_call("call-1", "pay", "{}")])];
    let broken = Error::new(ErrorKind::ChatClient, "the connection broke");
    let client = FakeClient::new([Reply::Broken(call, broken), say("ok").into()]);
    let caller = container(agent(&client, vec![pay]), &MemoryStateStores::new());
    let task = caller.send(text("pay")).await;
    assert_eq!(state(&task), "TASK_STATE_FAILED");
    let next = in_time(caller.send(beside(&task, text("hello")))).await;
    assert_eq!(state(&next), "TASK_STATE_COMPLETED");
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

/// Each form of an answer that is not a clear yes or no for each question.
#[tokio::test]
async fn an_unclear_answer_changes_nothing() {
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let both = vec![
        call("delete_file", "call-1", "/tmp/a"),
        call("delete_file", "call-2", "/tmp/b"),
    ];
    let client = script([both, vec![Content::text("Deleted.")]]);
    let caller = container(
        agent(&client, vec![careful("delete_file", &executed)]),
        &state,
    );
    let task = caller.send(text("delete")).await;
    let ids = request_ids(&task);
    assert_eq!(ids.len(), 2);
    let yes = json!({"approved": true});
    let unclear = [
        json!({"responses": {}}),
        json!({"responses": {(&*ids[0]): yes}}),
        json!({"responses": {(&*ids[0]): yes, (&*ids[1]): true}}),
        json!({"responses": {(&*ids[0]): yes, (&*ids[1]): {"approved": "yes"}}}),
        json!({"responses": {(&*ids[0]): yes, (&*ids[1]): {"approved": true, "call": {}}}}),
        json!({"responses": {(&*ids[0]): yes, (&*ids[1]): yes}, "other": 1}),
        json!({"responses": {(&*ids[0]): yes, (&*ids[1]): yes, "": yes}}),
        json!([1]),
    ];
    for data in unclear {
        let waiting = caller.send(on(&task, message(json!({"data": data})))).await;
        assert_eq!(crate::support::state(&waiting), "TASK_STATE_INPUT_REQUIRED");
        assert_eq!(request_ids(&waiting), ids);
    }
    let mut twice = decide(&ids, true);
    let part = twice["parts"][0].clone();
    twice["parts"].as_array_mut().unwrap().push(part);
    let waiting = caller.send(on(&task, twice)).await;
    let notice = crate::support::status_text(&waiting);
    assert_eq!(notice, "Duplicate approval replies are not allowed.");
    assert_eq!((client.calls(), executed.all().len()), (1, 0));
    // The person still can decide, and only a yes runs the tool.
    let done = caller.send(on(&task, decide(&ids, false))).await;
    assert_eq!(crate::support::state(&done), "TASK_STATE_COMPLETED");
    assert_eq!(executed.all().len(), 0);
}

/// The program sets the value of an argument. The person sees this, and not the value of the model. The recorded call runs.
#[tokio::test]
async fn a_person_sees_what_the_program_sets() {
    let (executed, state) = (Executed::default(), MemoryStateStores::new());
    let tool = careful("delete_file", &executed);
    let tool = tool.change(|spec| spec.forced_arguments = ["path".to_owned()].into());
    let first = vec![call("delete_file", "call-1", "/tmp/a")];
    let client = script([first, vec![Content::text("Deleted.")]]);
    let caller = container(agent(&client, vec![tool]), &state);
    let task = caller.send(text("delete")).await;
    let shown = task.to_string();
    assert!(shown.contains(SET_BY_THE_PROGRAM), "{shown}");
    assert!(!shown.contains("/tmp/a"), "{shown}");
    let done = caller
        .send(on(&task, decide(&request_ids(&task), true)))
        .await;
    assert_eq!(crate::support::state(&done), "TASK_STATE_COMPLETED");
    assert_eq!(executed.all(), ["delete_file:/tmp/a"]);
}
