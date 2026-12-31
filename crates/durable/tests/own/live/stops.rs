//! A person stops a turn.

use agent_framework_core::types::{ContentKind, ErrorKind, FunctionCall};
use agent_framework_core::{AgentExt, StopToken};
use agent_framework_durable::client::DecidedState;
use agent_framework_durable::orchestration::DecidedEnd;
use agent_framework_durable::{Decisions, RunAnswer};
use agent_framework_testkit::{answer, results, say};

use super::*;

fn call() -> Reply {
    answer(vec![FunctionCall::new("call_1", "wait", "{}").into()]).into()
}

/// The code of the error in an answer.
fn code(answer: &RunAnswer) -> Option<&str> {
    let mut contents = answer
        .response
        .messages
        .iter()
        .flat_map(|one| &one.contents);
    contents.find_map(|content| match &content.kind {
        ContentKind::Error(error) => error.error_code.as_deref(),
        _ => None,
    })
}

#[tokio::test]
async fn a_stop_ends_a_turn_with_a_tool_that_never_answers_and_the_conversation_goes_on() {
    let started = Arc::new(Notify::new());
    let model = FakeClient::new([call(), say("after").into()]);
    let room = Room::open(Arc::new(MemoryLive::new()), &model, vec![endless(&started)]);
    let session = room.agent().create_session();
    let request = DurableRunRequest::new("hi", "t").unwrap();
    let handle = room.agent().start(&request, Some(&session)).await.unwrap();
    in_time(started.notified()).await;
    handle.stop().await.unwrap();
    handle.stop().await.unwrap();
    let end = in_time(handle.answer()).await;
    assert_eq!(code(&end), Some("Cancelled"));
    assert_eq!(model.calls(), 1);
    // A stop after the end changes nothing.
    handle.stop().await.unwrap();
    assert_eq!(code(&in_time(handle.answer()).await), Some("Cancelled"));

    let agent = room.agent();
    let next = agent.run("and now?").session(&session.session);
    assert_eq!(in_time(next).await.unwrap().text(), "after");
    let last = model.requests().pop().unwrap();
    let known = results(last.messages.visible());
    assert_eq!(
        known.len(),
        1,
        "the call of the tool has a result: {known:?}"
    );
}

/// The turn waits for another one, and the person does not want it any more.
#[tokio::test]
async fn a_stop_before_the_turn_starts_asks_no_model() {
    let model = FakeClient::new([say("unused")]);
    let live = Arc::new(MemoryLive::new());
    let room = Room::open(Arc::clone(&live) as _, &model, Vec::new());
    let session = room.agent().create_session();
    let address = session.address().unwrap().unwrap();
    let handle = room.agent().handle(address, "t").unwrap();
    handle.stop().await.unwrap();
    let request = DurableRunRequest::new("hi", "t").unwrap();
    let handle = room.agent().start(&request, Some(&session)).await.unwrap();
    assert_eq!(code(&in_time(handle.answer()).await), Some("Cancelled"));
    assert_eq!(model.calls(), 0);
}

/// The token of the caller reaches the worker. A reader that only had enough does not stop the turn.
#[tokio::test]
async fn the_stop_token_of_a_remote_agent_stops_the_turn_on_the_worker() {
    let started = Arc::new(Notify::new());
    let model = FakeClient::new([call(), say("after").into()]);
    let room = Room::open(Arc::new(MemoryLive::new()), &model, vec![endless(&started)]);
    let session = room.agent().create_session();
    let token = StopToken::new();
    let run = room.agent();
    let run = run
        .run("hi")
        .session(&session.session)
        .stop(&token)
        .stream();
    let stop = async {
        started.notified().await;
        token.stop("a person");
    };
    let (end, ()) = in_time(async { tokio::join!(run.finish(), stop) }).await;
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    // The entity takes this turn only after the other one ended.
    let agent = room.agent();
    let next = agent.run("and now?").session(&session.session);
    assert_eq!(in_time(next).await.unwrap().text(), "after");
}

#[tokio::test]
async fn a_stop_without_a_channel_says_so() {
    let model = FakeClient::new([say("done")]);
    let room = Room::open(Arc::new(MemoryLive::new()), &model, Vec::new());
    let client = DurableClient::new(room.hub.clone());
    let agent = client.agent("poet").unwrap();
    let request = DurableRunRequest::new("hi", "t").unwrap();
    let handle = agent.start(&request, None).await.unwrap();
    let error = handle.stop().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(
        in_time(handle.updates(None).collect::<Vec<_>>())
            .await
            .len(),
        0
    );
}

/// The cancel of a run with decisions does not wait until the agent needs a person.
#[tokio::test]
async fn a_cancel_stops_the_turn_that_works_now() {
    let started = Arc::new(Notify::new());
    let model = FakeClient::new([call(), say("unused").into()]);
    let room = Room::open(Arc::new(MemoryLive::new()), &model, vec![endless(&started)]);
    let request = DurableRunRequest::new("hi", "t").unwrap();
    let agent = room.agent();
    let run = agent.start_decided(&request, None, Decisions::default());
    let run = run.await.unwrap();
    in_time(started.notified()).await;
    run.cancel().await.unwrap();
    let end = in_time(run.wait(None)).await.unwrap();
    let Some(DecidedState::Ended(end)) = end else {
        panic!("the run ended: {end:?}");
    };
    assert_eq!(end.end, DecidedEnd::Cancelled);
    assert_eq!(model.calls(), 1);
}
