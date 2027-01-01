//! Messages that wait in a session: when they stay there, and what the service gets.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, Message};
use agent_framework_core::{ChatRequest, Delivery, MessageSource as _, Session, Tool};
use agent_framework_engine::{
    LoopConfig, RunEnd, SessionInbox, enqueue_messages, pending_messages,
};
use agent_framework_testkit::{
    FakeClient, Play, Played, Reply, answer, in_time, options, partial, say, update,
};
use serde_json::json;

use super::{call, gives, with_conversation};

fn play(client: &FakeClient, session: &Session, tools: &[Tool]) -> Play {
    let inbox = SessionInbox::new(session);
    Play::new(client, options(tools))
        .session(session)
        .request(|request| request.late_messages = Some(Arc::new(inbox)))
}

fn waiting(session: &Session) -> Vec<String> {
    let messages = pending_messages(session).unwrap();
    messages.iter().map(Message::text).collect()
}

fn texts(request: &ChatRequest) -> Vec<String> {
    request.messages.visible().map(Message::text).collect()
}

/// An answer during which the user writes a message.
fn during(session: &Session, response: ChatResponse, text: &'static str) -> Reply {
    let session = session.clone();
    Reply::decide(move |_| {
        enqueue_messages(&session, text).unwrap();
        response.clone()
    })
}

/// Runs, and gives the end and the messages that still wait after a load of the saved session.
async fn left(play: Play, session: &Session) -> (Played, Vec<String>) {
    let played = play.run(false).await;
    let saved = json!(session).to_string();
    let loaded: Session = serde_json::from_str(&saved).unwrap();
    (played, waiting(&loaded))
}

#[tokio::test]
async fn a_message_stays_in_the_session_when_the_run_cannot_go_on() {
    let session = Session::new();
    let client = FakeClient::new([answer(vec![call("1", "work")])]);
    let client = client.with_final(during(&session, say("last"), "after the limit"));
    let limited = |config: &mut LoopConfig| config.limits.model_calls = 1;
    let run = play(&client, &session, &[gives("work", "ok")]).config(limited);
    let (played, waiting) = left(run, &session).await;
    assert!(matches!(played.end.unwrap().end, RunEnd::Limited(_)));
    assert_eq!(waiting, ["after the limit"]);

    let session = Session::new();
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let pause = answer(vec![call("1", "host")]);
    let client = FakeClient::new([during(&session, pause, "in the pause")]);
    let (played, waiting) = left(play(&client, &session, &[host]), &session).await;
    assert_eq!(played.end.unwrap().end, RunEnd::Paused);
    assert_eq!(waiting, ["in the pause"]);
}

/// One model call without the loop takes no messages. So none is lost.
#[tokio::test]
async fn a_message_stays_in_the_session_without_the_loop() {
    let session = Session::new();
    enqueue_messages(&session, "wait").unwrap();
    let client = FakeClient::default();
    let run = play(&client, &session, &[]).config(|config| config.is_enabled = false);
    let (played, waiting) = left(run, &session).await;
    assert!(played.end.is_ok());
    assert_eq!(waiting, ["wait"]);
}

/// The error shows what the run had. The session keeps the message for the next run.
#[tokio::test]
async fn a_failed_run_shows_its_messages_and_the_session_keeps_them() {
    let session = Session::new();
    let first = during(&session, answer(vec![call("1", "work")]), "also this");
    let client = FakeClient::new([first]).then(Error::new(ErrorKind::ChatClient, "down"));
    let run = play(&client, &session, &[gives("work", "ok")]);
    let (played, waiting) = left(run, &session).await;
    let made = partial(&played.end.unwrap_err());
    assert_eq!(made.messages.last().unwrap().text(), "also this");
    assert_eq!(waiting, ["also this"]);
}

/// The service has the first answers in its conversation. Its last answer names none, so the next model call needs all messages again.
#[tokio::test]
async fn a_service_that_forgets_its_conversation_gets_all_messages_again() {
    for is_streamed in [false, true] {
        let session = Session::new();
        let first = with_conversation(say("first"), "c1");
        let client = FakeClient::new([
            during(&session, first, "two"),
            during(&session, say("second"), "three"),
            say("third").into(),
        ]);
        let run = play(&client, &session, &[]).config(|config| config.limits.model_calls = 5);
        let answer = run.run(is_streamed).await.end.unwrap();
        let requests = client.requests();
        assert_eq!(texts(&requests[1]), ["two"]);
        assert_eq!(requests[1].options.conversation_id.as_deref(), Some("c1"));
        assert_eq!(
            texts(&requests[2]),
            ["hello", "first", "two", "second", "three"]
        );
        assert_eq!(requests[2].options.conversation_id, None);
        let all: Vec<String> = answer.response.messages.iter().map(Message::text).collect();
        assert_eq!(all, ["first", "two", "second", "three", "third"]);
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn an_inbox_gives_each_message_one_time() {
    let session = Session::new();
    enqueue_messages(&session, Vec::<Message>::new()).unwrap();
    assert!(session.state().unwrap().is_empty());
    enqueue_messages(&session, ["one", "two"].map(Message::user).to_vec()).unwrap();
    let (first, second) = (SessionInbox::new(&session), SessionInbox::new(&session));
    assert!(!first.close().await.unwrap());
    let (a, b) = tokio::join!(first.receive(), second.receive());
    let taken = [a.unwrap(), b.unwrap()].concat();
    let texts: Vec<String> = taken.iter().map(|(_, message)| message.text()).collect();
    assert_eq!(texts, ["one", "two"]);
    assert_ne!(taken[0].0, taken[1].0);
    assert!(first.close().await.unwrap());
}

/// A direct run can take messages from a session and have none itself. Then the session of the messages keeps them until an answer has
/// them.
#[tokio::test]
async fn a_dropped_run_without_a_session_loses_no_message() {
    let session = Session::new();
    let run = |client: &FakeClient| {
        let inbox = SessionInbox::new(&session);
        Play::new(client, options(&[]))
            .request(|request| request.late_messages = Some(Arc::new(inbox)))
    };
    enqueue_messages(&session, "one").unwrap();
    let first = FakeClient::new([Reply::Silent(vec![update(vec![Content::text("so")])])]);
    let mut stream = run(&first).open(Delivery::Streamed).unwrap();
    in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(waiting(&session), [""; 0], "the run that works has it");
    drop(stream);
    assert_eq!(waiting(&session), ["one"]);

    let second = FakeClient::new([say("done"), say("again")]);
    run(&second).whole().await.unwrap();
    assert_eq!(texts(&second.requests()[0]), ["hello", "one"]);
    assert_eq!(waiting(&session), [""; 0]);
    run(&second).whole().await.unwrap();
    assert_eq!(texts(&second.requests()[1]), ["hello"]);
}
