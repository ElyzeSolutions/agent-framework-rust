//! Background agents when a run ends, a program starts again, two agents share a session, or a model writes something bad.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::{ChatAgent, OwnKeys, RunEnd};
use agent_framework_core::types::{AgentResponse, Message, Role};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, ContextProvider as _, MiddlewareSet, RunLimits, RunRequest,
    Session, Turn, Values,
};
use agent_framework_harness::BackgroundAgentsProvider;
use agent_framework_harness::background::{BackgroundTaskStatus, BackgroundTasks};
use agent_framework_harness::looping::{AgentLoop, BackgroundTasksRunning};
use agent_framework_testkit::{ActingAgent, FakeClient, in_time, restored, say};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::background::{Desk, Gate, Worker, provider, until};
use crate::talk::{Talk, call, empty_call, guarded};

const START: &str = "background_agents_start_task";

/// A call of the model that starts a task.
fn start(id: &str) -> agent_framework_core::types::Content {
    let arguments = json!({"agent_name": "worker", "input": "go", "description": id});
    call(id, START, arguments)
}

fn talk(background: &BackgroundAgentsProvider) -> Talk {
    Talk::build(|agent| agent.provider(background.clone()))
}

/// The reader drops the stream, or a person stops the run. The task works on, and the next run reads its answer.
#[tokio::test]
async fn a_task_outlives_its_run() {
    for is_stopped in [false, true] {
        let gate = Gate::default();
        let worker = Worker::new("worker").says("the facts").after(&gate);
        let talk = talk(&provider(&[&worker]));
        talk.calls([start("1")]);
        let request = RunRequest {
            input: vec![Message::user("go")],
            session: Some(talk.session.clone()),
            ..RunRequest::default()
        };
        let stop = request.stop.clone();
        let mut stream = talk.agent.respond(request);
        in_time(async {
            tokio::select! {
                () = async { while stream.next().await.is_some() {} } => {}
                () = worker.began(1) => {}
            }
        })
        .await;
        if is_stopped {
            stop.stop("enough");
            let _ = in_time(stream.finish()).await;
        } else {
            drop(stream);
        }
        assert!(!worker.requests()[0].stop.is_stopped());
        gate.open();
        let results = json!({"task_id": 1});
        let wait = json!({"task_ids": [1]});
        talk.calls([call(
            "2",
            "background_agents_wait_for_first_completion",
            wait,
        )])
        .calls([call("3", "background_agents_get_task_results", results)])
        .says("done");
        talk.goes("next").await;
        let texts: Vec<_> = talk
            .last_request()
            .iter()
            .map(|it| json!(it).to_string())
            .collect();
        assert!(
            texts.iter().any(|text| text.contains("the facts")),
            "{texts:?}"
        );
    }
}

/// Nothing of the outer run goes to a task, but its text.
#[tokio::test]
async fn a_task_inherits_nothing() {
    let worker = Worker::new("worker");
    let talk = talk(&provider(&[&worker]));
    talk.says("hello");
    talk.goes("first").await;
    talk.calls([start("1")]).says("done");
    let run = talk.run_with("go", |request| {
        request.values = Values::new().with(7_u8).with_json("person", "p");
        request.limits = Some(RunLimits::default().with_model_calls(2));
    });
    let _ = run.await.response();
    worker.began(1).await;
    let request = &worker.requests()[0];
    let session = request.session.as_ref().unwrap();
    assert_ne!(session.id(), talk.session.id());
    assert_eq!(session.state().unwrap().len(), 0);
    assert_eq!(request.values.get::<u8>(), None);
    assert_eq!(request.values.all_json().len(), 0);
    assert!(request.limits.is_none() && request.observer.is_none());
    assert!(request.late_messages.is_none());
    assert_eq!(
        request.input.iter().map(Message::text).collect::<Vec<_>>(),
        ["go"]
    );
}

/// The program can give its values to the tasks, and limits of their own. Facts about the outer run stay out.
#[tokio::test]
async fn a_task_can_have_the_values_of_the_program() {
    let worker = Worker::new("worker");
    let limits = RunLimits::default().with_model_calls(3);
    let background = provider(&[&worker]).shares_values().with_limits(limits);
    let talk = talk(&background);
    talk.calls([start("1")]).says("done");
    let run = talk.run_with("go", |request| {
        request.values = Values::new().with(7_u8).with_json("person", "p");
    });
    let _ = run.await.response();
    worker.began(1).await;
    let request = &worker.requests()[0];
    assert_eq!(request.values.get::<u8>(), Some(&7));
    assert_eq!(request.values.json("person"), Some(&json!("p")));
    assert!(request.values.get::<OwnKeys>().is_none());
    assert!(request.values.get::<AgentInfo>().is_none());
    assert!(request.values.get::<RunEnd>().is_none());
    assert_eq!(request.limits.as_ref().unwrap().model_calls, 3);
}

/// Nobody can read the answer or stop the task any more, so it ends.
#[tokio::test]
async fn tasks_end_with_their_last_owner() {
    let gate = Gate::default();
    let worker = Worker::new("worker")
        .says("late")
        .after(&gate)
        .ignores_stop();
    let watch = Arc::new(());
    let desk = Desk::new(&[&worker.clone().with_mark(&watch)]).await;
    desk.start("worker", "job").await;
    worker.began(1).await;
    assert_eq!(Arc::strong_count(&watch), 3);
    drop(desk);
    until(|| Arc::strong_count(&watch) == 1).await;
}

/// A program that builds its agent for each request keeps the tasks itself.
#[tokio::test]
async fn tasks_live_in_a_place_of_the_program() {
    let gate = Gate::default();
    let worker = Worker::new("worker").says("answer").after(&gate);
    let (tasks, session) = (BackgroundTasks::new(), Session::new());
    let first = provider(&[&worker]).with_tasks(&tasks);
    Desk::of(&first, &session)
        .await
        .start("worker", "job")
        .await;
    drop(first);
    let session = restored(&session);
    let second = provider(&[&worker]).with_tasks(&tasks);
    let desk = Desk::of(&second, &session).await;
    gate.open();
    assert_eq!(
        desk.wait(&[1]).await,
        "Task 1 finished with status: completed."
    );
    assert_eq!(desk.results(1).await, "answer");
}

/// Another process loads the session. It knows that the task is gone, and the model can clear it.
#[tokio::test]
async fn a_restart_loses_the_work_and_says_so() {
    let worker = Worker::slow("worker");
    let desk = Desk::new(&[&worker]).await;
    desk.start("worker", "job").await;
    let after = Desk::of(&provider(&[&worker]), &restored(&desk.session)).await;
    let message = after.turn.context()[0].1[0].text();
    assert_eq!(
        message,
        "### Current background tasks\n- Task 1 [lost] (worker): job"
    );
    assert!(after.go_on(1).await.contains("its session was lost"));
    assert!(
        after
            .start("worker", "new")
            .await
            .contains("task 2 started")
    );
    assert_eq!(after.clear(1).await, "Task 1 cleared.");
}

/// Two agents with providers of their own write to one session. The one without the task says "lost", and the one with it corrects it.
#[tokio::test]
async fn two_agents_with_one_session_do_not_lose_a_task() {
    let gate = Gate::default();
    let worker = Worker::new("worker").says("answer").after(&gate);
    let session = Session::new();
    let one = Desk::of(&provider(&[&worker]), &session).await;
    let two = Desk::of(&provider(&[&worker]), &session).await;
    one.start("worker", "first").await;
    assert!(
        two.start("worker", "second")
            .await
            .contains("task 2 started")
    );
    assert!(two.all().await.contains("[lost] (worker): first"));
    assert!(one.all().await.contains("[running] (worker): first"));
    gate.open();
    assert_eq!(
        one.wait(&[1]).await,
        "Task 1 finished with status: completed."
    );
    assert_eq!(two.results(1).await, "answer");
}

/// Many writers of two agents that share the tasks. Each task is there one time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_agents_start_tasks_at_the_same_time() {
    let (tasks, session) = (BackgroundTasks::new(), Session::new());
    let worker = Worker::new("worker");
    let mut starts = Vec::new();
    for _ in 0..2 {
        let provider = provider(&[&worker]).with_tasks(&tasks);
        let desk = Arc::new(Desk::of(&provider, &session).await);
        for _ in 0..50 {
            let desk = Arc::clone(&desk);
            starts.push(tokio::spawn(async move {
                desk.start("worker", "job").await;
                desk.all().await;
                desk
            }));
        }
    }
    let desks = in_time(futures_util::future::join_all(starts)).await;
    let desk = desks[0].as_ref().unwrap();
    for id in 1..=100 {
        desk.ended(id).await;
    }
    let ids: Vec<_> = desk
        .provider
        .tasks(&session)
        .unwrap()
        .iter()
        .map(|it| it.id)
        .collect();
    assert_eq!(ids, Vec::from_iter(1..=100));
    assert_eq!(worker.runs(), 100);
}

/// An agent that breaks.
struct Broken(AgentInfo);

impl Agent for Broken {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        AgentStream::from_future(async {
            tokio::task::yield_now().await;
            assert!(self_is_fine(), "the agent breaks");
            Ok(AgentStream::from_response(AgentResponse::default()))
        })
    }
}

fn self_is_fine() -> bool {
    false
}

#[tokio::test]
async fn a_panic_of_an_agent_is_a_failed_task() {
    let info = AgentInfo {
        name: Some("worker".into()),
        ..AgentInfo::default()
    };
    let provider = BackgroundAgentsProvider::new([Arc::new(Broken(info)) as _]).unwrap();
    let desk = Desk::of(&provider, &Session::new()).await;
    desk.start("worker", "job").await;
    assert_eq!(
        desk.wait(&[1]).await,
        "Task 1 finished with status: failed."
    );
    assert_eq!(desk.results(1).await, "Task failed: The agent panicked.");
}

/// Nobody answers the question of a task, so an empty answer would hide it.
#[tokio::test]
async fn a_task_that_needs_an_approval_fails() {
    let tool = guarded("delete", "deleted");
    let client = FakeClient::default();
    drop(
        client
            .clone()
            .then(agent_framework_testkit::answer(vec![empty_call(
                "1", "delete",
            )])),
    );
    let inner = ChatAgent::builder(client)
        .name("worker")
        .tools(tool.clone());
    let inner = Arc::new(inner.build().unwrap());
    let provider = BackgroundAgentsProvider::new([inner as _]).unwrap();
    let desk = Desk::of(&provider, &Session::new()).await;
    desk.start("worker", "job").await;
    desk.wait(&[1]).await;
    let expected = "Task failed: The agent needs an approval for delete, and nobody can give it to a background task.";
    assert_eq!(desk.results(1).await, expected);
    assert_eq!(tool.call_count(), 0);
}

#[tokio::test]
async fn the_number_of_running_tasks_has_a_limit() {
    let gate = Gate::default();
    let worker = Worker::new("worker")
        .says("one")
        .after(&gate)
        .says("two")
        .after(&gate);
    let two = NonZeroUsize::new(2).unwrap();
    let provider = provider(&[&worker]).with_most_running(two);
    let desk = Desk::of(&provider, &Session::new()).await;
    desk.start("worker", "1").await;
    desk.start("worker", "2").await;
    let said = desk.start("worker", "3").await;
    assert!(
        said.starts_with("Error: 2 background tasks are running"),
        "{said}"
    );
    gate.open();
    desk.wait(&[1]).await;
    desk.wait(&[2]).await;
    assert!(desk.start("worker", "3").await.contains("task 3 started"));
}

/// A damaged list stops the run before a task starts. Nothing is written over it.
#[tokio::test]
async fn a_damaged_list_stops_the_run() {
    let worker = Worker::new("worker");
    let desk = Desk::new(&[&worker]).await;
    let damaged = json!({"tasks": [{"id": "x"}]});
    desk.session.set("background_agents", damaged.clone());
    let mut turn = Turn::default();
    turn.session = desk.session.clone();
    desk.provider.before_run(&mut turn).await.unwrap_err();
    let arguments = json!({"agent_name": "worker", "input": "go", "description": "d"});
    crate::support::try_call(&desk.turn, START, arguments)
        .await
        .unwrap_err();
    tokio::task::yield_now().await;
    assert_eq!(worker.runs(), 0);
    let state = desk.session.get::<Value>("background_agents").unwrap();
    assert_eq!(state, Some(damaged));
}

/// Numbers that no task has, and a counter at its end. Unknown fields of another version stay.
#[tokio::test]
async fn strange_numbers_do_no_harm() {
    let desk = Desk::new(&[&Worker::new("worker")]).await;
    for id in [i64::MIN, -1, 0, i64::MAX] {
        assert!(desk.results(id).await.contains("No task found"));
        assert!(desk.wait(&[id, id]).await.starts_with("Error:"));
    }
    let state = json!({"next_task_id": i64::MAX, "tasks": [], "newer": true});
    desk.session.set("background_agents", state);
    desk.start("worker", "last").await;
    desk.start("worker", "one more").await;
    let state = desk.session.get::<Value>("background_agents").unwrap();
    assert_eq!(state.unwrap()["newer"], json!(true));
}

/// A look at the tasks changes nothing, so a store does not save the session again.
#[tokio::test]
async fn a_look_does_not_change_the_session() {
    let desk = Desk::new(&[&Worker::slow("worker")]).await;
    desk.start("worker", "job").await;
    let revision = desk.session.revision();
    desk.results(1).await;
    desk.all().await;
    desk.next().await;
    assert_eq!(desk.session.revision(), revision);
}

/// Sessions without a task leave nothing behind.
#[tokio::test]
async fn sessions_without_a_task_take_no_memory() {
    let provider = provider(&[&Worker::slow("worker")]);
    let busy = Desk::of(&provider, &Session::new()).await;
    busy.start("worker", "job").await;
    for _ in 0..1000 {
        Desk::of(&provider, &Session::new()).await;
    }
    let text = format!("{provider:?}");
    let (_, count) = text.split_once("sessions: ").unwrap();
    let count: String = count.chars().take_while(char::is_ascii_digit).collect();
    assert!(count.parse::<usize>().unwrap() < 40, "{text}");
    assert_eq!(busy.results(1).await, "Task 1 is still running.");
}

/// A fresh context forgets the answers of the rounds, but not the work that goes on.
#[tokio::test]
async fn a_fresh_loop_keeps_the_running_tasks() {
    let gate = Gate::default();
    let worker = Worker::new("worker").says("the facts").after(&gate);
    let background = provider(&[&worker]);
    let agent_loop = AgentLoop::new(BackgroundTasksRunning::new(&background)).fresh_context();
    let talk = Talk::build(|agent| {
        agent
            .provider(background.clone())
            .middleware(MiddlewareSet::new().with_agent(agent_loop))
    });
    let wait = json!({"task_ids": [1]});
    talk.calls([start("1")])
        .says("I started it.")
        .calls([call(
            "2",
            "background_agents_wait_for_first_completion",
            wait,
        )])
        .then(say("The facts are here."));
    let open = async {
        until(|| talk.client.calls() == 3).await;
        gate.open();
    };
    let both = Box::pin(async { tokio::join!(talk.run("go"), open) });
    let (played, ()) = in_time(both).await;
    assert!(played.response().text().ends_with("The facts are here."));
    let request = &talk.client.requests()[2];
    let texts: Vec<_> = request
        .messages
        .entries()
        .iter()
        .map(|it| it.message.text())
        .collect();
    let has = |part: &str| texts.iter().any(|text| text.contains(part));
    assert!(
        has("- Task 1 [running] (worker): 1") && has("1 background task(s) running"),
        "{texts:?}"
    );
    // The note of the first round is there, but not its answer.
    assert!(!texts.iter().any(|text| text == "I started it."));
    let last = &background.tasks(&talk.session).unwrap()[0];
    assert_eq!(last.status, BackgroundTaskStatus::Completed);
    assert!(
        request
            .messages
            .entries()
            .iter()
            .all(|it| it.message.role != Role::TOOL)
    );
}

/// A stop in order is enough for an agent of the framework. The release does not wait for its limit.
#[tokio::test]
async fn an_agent_of_the_framework_stops_at_once() {
    let client = FakeClient::new([agent_framework_testkit::Reply::Silent(Vec::new())]);
    let inner = ChatAgent::builder(client.clone())
        .name("worker")
        .build()
        .unwrap();
    let provider = BackgroundAgentsProvider::new([Arc::new(inner) as _]).unwrap();
    let desk = Desk::of(&provider, &Session::new()).await;
    desk.start("worker", "job").await;
    until(|| client.open_requests() == 1).await;
    let release = provider.release_session(&desk.session, Duration::MAX);
    in_time(release).await.unwrap();
    assert_eq!(client.open_requests(), 0);
    assert!(desk.results(1).await.contains("session was released"));
}

/// A server asks for it before it uses one agent for all people.
#[test]
fn the_provider_names_the_memory_of_its_agents() {
    let agent = ActingAgent::saying("ok").remembering();
    let provider = BackgroundAgentsProvider::new([Arc::new(agent.clone()) as _]).unwrap();
    assert_eq!(provider.state_ids(), agent.state_ids());
}
