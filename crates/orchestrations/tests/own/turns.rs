//! A team that works as one agent, with several questions in one session. No model sees a message two times, and none misses one.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, ErrorKind, Message, Result};
use agent_framework_core::{Agent, AgentExt as _, Session};
use agent_framework_orchestrations::{
    ConcurrentBuilder, GroupChatBuilder, HandoffBuilder, MagenticBuilder, RoundRobinManager,
    SequentialBuilder, handoff_tool_name,
};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, restored, say};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, RunCheckpoints, Workflow, WorkflowAgent,
};
use futures_util::StreamExt as _;

const END: &str = "The group chat has reached the maximum number of rounds.";

/// A model that numbers its answers: `a1`, `a2` and so on.
fn model(name: &str) -> FakeClient {
    FakeClient::new((1..=5).map(|number| say(format!("{name}{number}"))))
}

fn agent(name: &str, client: &FakeClient) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).id(name).name(name);
    agent.save_each_call(true).build().unwrap()
}

/// All texts that the model got in its call with this number.
fn seen(client: &FakeClient, call: usize) -> Vec<String> {
    let request = client.requests().remove(call);
    let texts = request.messages.visible().map(Message::text);
    texts.filter(|text| !text.is_empty()).collect()
}

fn hosted(workflow: &Workflow) -> WorkflowAgent {
    workflow.as_agent().name("team").build().unwrap()
}

async fn ask(team: &WorkflowAgent, session: &Session, text: &str) -> Result<String> {
    let answer = in_time(team.run(text).session(session)).await?;
    Ok(answer.text())
}

/// Asks this in one session.
async fn talk(team: &WorkflowAgent, session: &Session, questions: &[&str]) {
    for question in questions {
        ask(team, session, question).await.unwrap();
    }
}

fn chat(a: &FakeClient, b: &FakeClient) -> GroupChatBuilder {
    let team = GroupChatBuilder::new([Arc::new(agent("a", a)), Arc::new(agent("b", b))]);
    let team = team.manager(RoundRobinManager::new).max_rounds(2);
    team.name("chat").output_from_all()
}

/// Its agents know the conversation only up to their own answer. So they get all of it, and forget the turn before.
#[tokio::test]
async fn a_sequential_team_gets_the_whole_conversation_each_time() {
    let (a, b) = (model("a"), model("b"));
    let build = || {
        let team = SequentialBuilder::new([Arc::new(agent("a", &a)), Arc::new(agent("b", &b))]);
        hosted(&team.build().unwrap())
    };
    let (team, session) = (build(), Session::new());
    talk(&team, &session, &["q1", "q2", "q3"]).await;
    assert_eq!(seen(&a, 1), ["q1", "b1", "q2"]);
    assert_eq!(seen(&b, 1), ["q1", "b1", "q2", "a2"]);
    assert_eq!(seen(&a, 2), ["q1", "b1", "q2", "b2", "q3"]);
    assert_eq!(seen(&b, 2), ["q1", "b1", "q2", "b2", "q3", "a3"]);
    talk(&build(), &restored(&session), &["q4"]).await;
    assert_eq!(seen(&a, 3), ["q1", "b1", "q2", "b2", "q3", "b3", "q4"]);
}

/// Also when a person approves each answer: then each agent is inside of a workflow of its own.
#[tokio::test]
async fn an_agent_with_approvals_forgets_the_turn_before() {
    let a = model("a");
    let team = SequentialBuilder::new([Arc::new(agent("a", &a))]).with_request_info();
    let workflow = team.build().unwrap();
    let (team, session) = (hosted(&workflow), Session::new());
    for question in ["q1", "q2"] {
        ask(&team, &session, question).await.unwrap();
        let id = workflow.open_requests()[0].request_id.clone();
        let yes = r#"{"messages": []}"#;
        let yes: Content = Content::function_result(id.as_str(), yes);
        in_time(team.run(yes).session(&session)).await.unwrap();
    }
    assert_eq!(seen(&a, 1), ["q1", "a1", "q2"]);
}

#[tokio::test]
async fn a_concurrent_team_gets_the_whole_conversation_each_time() {
    let (a, b) = (model("a"), model("b"));
    let build = || {
        let team = ConcurrentBuilder::new([Arc::new(agent("a", &a)), Arc::new(agent("b", &b))]);
        hosted(&team.build().unwrap())
    };
    let (team, session) = (build(), Session::new());
    talk(&team, &session, &["q1", "q2", "q3"]).await;
    for client in [&a, &b] {
        assert_eq!(seen(client, 1), ["q1", "a1", "b1", "q2"]);
        let third = ["q1", "a1", "b1", "q2", "a2", "b2", "q3"];
        assert_eq!(seen(client, 2), third);
    }
    talk(&build(), &restored(&session), &["q4"]).await;
    assert_eq!(seen(&a, 3).len(), 10);
}

#[tokio::test]
async fn a_group_chat_gets_only_the_new_messages() {
    let (a, b) = (model("a"), model("b"));
    let build = || hosted(&chat(&a, &b).build().unwrap());
    let (team, session) = (build(), Session::new());
    talk(&team, &session, &["q1", "q2", "q3"]).await;
    let mut third = vec!["q1", "a1", "b1", END, "q2", "a2", "b2", END, "q3"];
    assert_eq!(seen(&a, 1), third[..5]);
    assert_eq!(seen(&a, 2), third);
    third.push("a3");
    assert_eq!(seen(&b, 2), third);
    // The state is gone with the process, so the whole history of the session comes one time.
    let (team, session) = (build(), restored(&session));
    talk(&team, &session, &["q4", "q5"]).await;
    third.extend(["b3", END, "q4"]);
    assert_eq!(seen(&a, 3), third);
    third.extend(["a4", "b4", END, "q5"]);
    assert_eq!(seen(&a, 4), third);
}

/// Two processes work for the same session in turn. Each one gets what it missed.
#[tokio::test]
async fn an_old_state_gets_what_it_missed() {
    let (a, b) = (model("a"), model("b"));
    let build = || hosted(&chat(&a, &b).build().unwrap());
    let (first, second, session) = (build(), build(), Session::new());
    talk(&first, &session, &["q1"]).await;
    talk(&second, &session, &["q2"]).await;
    talk(&first, &session, &["q3"]).await;
    let third = ["q1", "a1", "b1", END, "q2", "a2", "b2", END, "q3"];
    assert_eq!(seen(&a, 2), third);
    talk(&second, &session, &["q4"]).await;
    let mut fourth = third.to_vec();
    fourth.extend(["a3", "b3", END, "q4"]);
    assert_eq!(seen(&a, 3), fourth);
}

#[tokio::test]
async fn a_checkpoint_knows_what_its_state_has() {
    let (a, b) = (model("a"), model("b"));
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || {
        let storage = Arc::<InMemoryCheckpointStorage>::clone(&storage);
        let workflow = chat(&a, &b).checkpoints(storage).build().unwrap();
        (hosted(&workflow), workflow)
    };
    let session = Session::new();
    let (team, workflow) = build();
    talk(&team, &session, &["q1"]).await;
    let first = workflow.last_checkpoint_id().unwrap();
    talk(&team, &session, &["q2"]).await;
    let second = workflow.last_checkpoint_id().unwrap();
    let third = ["q1", "a1", "b1", END, "q2", "a2", "b2", END, "q3"];
    // The first checkpoint misses the second turn. The other one misses nothing.
    for (call, id) in [first, second].into_iter().enumerate() {
        assert!(storage.load(&id).await.is_ok());
        let (team, _) = build();
        let run = team.run("q3").session(&restored(&session));
        in_time(run.value(RunCheckpoints::from(id))).await.unwrap();
        assert_eq!(seen(&a, 2 + call), third);
    }
}

/// The people of two sessions never read each other, and the first one still finds its conversation.
#[tokio::test]
async fn another_session_starts_with_a_clean_team() {
    let (a, b) = (model("a"), model("b"));
    let team = hosted(&chat(&a, &b).build().unwrap());
    let (one, other) = (Session::new(), Session::new());
    talk(&team, &one, &["mine"]).await;
    talk(&team, &other, &["yours"]).await;
    assert_eq!(seen(&a, 1), ["yours"]);
    talk(&team, &one, &["again"]).await;
    assert_eq!(seen(&a, 2), ["mine", "a1", "b1", END, "again"]);
}

/// The second session comes while the team works for the first one. It is refused, and changes nothing.
#[tokio::test]
async fn a_session_cannot_take_a_team_that_works() {
    let (a, b) = (model("a"), model("b"));
    let workflow = chat(&a, &b).build().unwrap();
    let team = hosted(&workflow);
    let (one, other) = (Session::new(), Session::new());
    talk(&team, &one, &["q1"]).await;
    let mut stream = team.run("q2").session(&one).stream();
    let mut parts = 0;
    while let Some(part) = in_time(stream.next()).await {
        part.unwrap();
        parts += 1;
        let error = ask(&team, &other, "yours").await.unwrap_err();
        assert!(error.message().contains("already running"));
        let direct = in_time(workflow.run("mine".to_owned())).await;
        assert!(direct.is_err());
    }
    assert!(parts > 1);
    drop(stream);
    talk(&team, &one, &["q3"]).await;
    let third = ["q1", "a1", "b1", END, "q2", "a2", "b2", END, "q3"];
    assert_eq!(seen(&a, 2), third);
    talk(&team, &other, &["yours"]).await;
    assert_eq!(seen(&a, 3), ["yours"]);
}

/// The first agent gives each question to the second one.
#[tokio::test]
async fn a_team_with_handoffs_gets_only_the_new_messages() {
    let hand = |number: usize| {
        let id = format!("call-{number}");
        let call = Content::function_call(id.as_str(), handoff_tool_name("b"), "{}");
        Reply::from(answer(vec![call]))
    };
    let a = FakeClient::new((1..=5).map(hand));
    let b = model("b");
    let build = || {
        let (first, second) = (agent("a", &a), agent("b", &b));
        let team = HandoffBuilder::new([&first, &second]).start_agent(&first);
        let is_end = |all: &[Message]| {
            let last = all.last().and_then(|one| one.author_name.as_deref());
            last == Some("b")
        };
        hosted(&team.termination_condition(is_end).build().unwrap())
    };
    let (team, session) = (build(), Session::new());
    talk(&team, &session, &["q1", "q2", "q3"]).await;
    let mut third = vec!["q1", "b1", "q2", "b2", "q3"];
    assert_eq!(seen(&a, 2), third);
    assert_eq!(seen(&b, 2), third);
    talk(&build(), &restored(&session), &["q4"]).await;
    third.extend(["b3", "q4"]);
    assert_eq!(seen(&a, 3), third);
}

/// A Magentic team does one task. A second session has a task of its own, and a new manager.
#[tokio::test]
async fn a_magentic_team_does_one_task_for_each_session() {
    let done = r#"{"is_request_satisfied": {"answer": true}, "is_in_loop": {"answer": false},
        "is_progress_being_made": {"answer": true}}"#;
    let task = ["facts", "plan", done, "the end"];
    let boss = FakeClient::new(task.into_iter().chain(task).map(say));
    let manager: Arc<dyn Agent> = Arc::new(agent("boss", &boss));
    let worker = model("w");
    let team = MagenticBuilder::new([Arc::new(agent("w", &worker))]).manager_agent(manager);
    let team = hosted(&team.build().unwrap());
    for question in ["first", "second"] {
        let session = Session::new();
        assert_eq!(ask(&team, &session, question).await.unwrap(), "the end");
        if question == "second" {
            let error = ask(&team, &session, "more").await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Workflow);
            assert!(error.message().contains("already been completed"));
        }
    }
    assert_eq!(boss.calls(), 8);
    let facts = seen(&boss, 4).join(" ");
    assert!(facts.contains("second") && !facts.contains("first"));
}
