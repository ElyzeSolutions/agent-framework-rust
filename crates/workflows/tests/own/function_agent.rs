//! A function workflow as an agent: what the tests of Microsoft do not cover.

use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, ErrorKind, Message, Result};
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    CheckpointStorage as _, FunctionWorkflow, InMemoryCheckpointStorage, RunCheckpoints,
    RunContext, WorkflowAgent,
};

type FunctionAgent = WorkflowAgent<FunctionWorkflow>;

/// Asks whether to go on, and tells the decision.
fn asking() -> FunctionWorkflow {
    let work = |messages: Vec<Message>, run: RunContext| async move {
        let seen = messages.len();
        let yes: bool = run.ask_with_id("go-on", "Go on?".to_owned()).await?;
        Ok(format!("{seen} messages, {yes}"))
    };
    FunctionWorkflow::builder("asking", work).build()
}

async fn run(
    agent: &FunctionAgent,
    input: impl Into<Message>,
    session: &Session,
) -> Result<Vec<Message>> {
    let run = agent.run(input.into()).session(session);
    Ok(in_time(run.into_future()).await?.messages)
}

/// The approval of the last question.
fn approve(answer: &[Message]) -> Content {
    let mut contents = answer.iter().flat_map(|message| &message.contents);
    let asked = contents.find(|one| matches!(one.kind, ContentKind::ApprovalRequest(_)));
    asked.unwrap().to_approval_response(true).unwrap()
}

#[tokio::test]
async fn an_approval_answers_a_question_and_the_history_goes_to_the_function() {
    let agent = asking().as_agent().build().unwrap();
    let session = Session::new();
    let asked = run(&agent, "first", &session).await.unwrap();
    let answer = run(&agent, approve(&asked), &session).await.unwrap();
    assert_eq!(answer[0].text(), "1 messages, true");
    let asked = run(&agent, "second", &session).await.unwrap();
    let answer = run(&agent, approve(&asked), &session).await.unwrap();
    // The history drops a question that has its answer.
    assert_eq!(answer[0].text(), "4 messages, true");
}

#[tokio::test]
async fn a_new_message_starts_again_while_a_question_is_open() {
    let agent = asking().as_agent().build().unwrap();
    let first = run(&agent, "first", &Session::new()).await.unwrap();
    let second = run(&agent, "second", &Session::new()).await.unwrap();
    assert_eq!(approve(&first), approve(&second));
    assert_eq!(agent.workflow().open_requests().len(), 1);
}

#[tokio::test]
async fn another_session_cannot_answer_a_question_of_a_function() {
    let agent = asking().as_agent().build().unwrap();
    let owner = Session::new();
    let asked = run(&agent, "first", &owner).await.unwrap();
    let foreign = run(&agent, approve(&asked), &Session::new()).await;
    assert_eq!(foreign.unwrap_err().kind(), ErrorKind::AgentInvalidRequest);
    let answer = run(&agent, approve(&asked), &owner).await.unwrap();
    assert_eq!(answer[0].text(), "1 messages, true");
}

#[tokio::test]
async fn another_process_answers_from_a_checkpoint() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let agent = || {
        let storage = Arc::<InMemoryCheckpointStorage>::clone(&storage);
        asking().as_agent().checkpoints(storage).build().unwrap()
    };
    let session = Session::new();
    let asked = run(&agent(), "first", &session).await.unwrap();
    let last = storage.latest("asking").await.unwrap().unwrap();
    let go_on = |session: &Session| {
        let agent = agent();
        let run = agent.run(Message::from(approve(&asked)));
        let checkpoint = RunCheckpoints::from(&*last.checkpoint_id);
        let run = run.value(checkpoint).session(session).into_future();
        async move { in_time(run).await }
    };
    let error = go_on(&Session::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest, "{error}");
    let answer = go_on(&Session::with_id(session.id())).await.unwrap();
    assert_eq!(answer.text(), "1 messages, true");
}

#[tokio::test]
async fn text_that_is_not_the_value_of_the_function_is_refused() {
    let double = |number: i64, _: RunContext| async move { Ok(number * 2) };
    let workflow = FunctionWorkflow::builder("double", double).build();
    let agent = workflow.as_agent().build().unwrap();
    let session = Session::new();
    let error = run(&agent, "ten", &session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(!error.message().contains("ten"));
    let error = run(&agent, "\"ten\"", &session).await.unwrap_err();
    assert!(error.message().contains("cannot handle input"), "{error}");
    assert_eq!(run(&agent, "10", &session).await.unwrap()[0].text(), "20");
}
