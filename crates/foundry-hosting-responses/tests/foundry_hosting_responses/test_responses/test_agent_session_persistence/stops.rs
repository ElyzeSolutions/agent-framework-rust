//! Callers that leave or stop an answer.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{Act, ActingAgent, agent_update, text_updates};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::support::sessions::{Sessions, until};
use crate::support::{Caller, Reader, agent, answers, ask, host, text};

const ID: &str = "caresp_0123456789abcdef00stops0stops0stops0stops0stops012";

struct Talk {
    caller: Caller,
    agent: ActingAgent,
    sessions: Sessions,
}

fn talk(act: Act) -> Talk {
    let (agent, sessions) = (agent(act), Sessions::default());
    let host = host(&agent).sessions(Arc::new(sessions.clone()));
    let caller = Caller::local(host).with_header("x-agent-response-id", ID);
    Talk {
        caller,
        agent,
        sessions,
    }
}

/// Says one word and works on.
fn started() -> Act {
    Act::Wait(vec![agent_update(None, vec![text("started")])])
}

impl Talk {
    /// Reads the answer until this event.
    async fn read(&self, kind: &str) -> Reader {
        let mut reader = Reader::new(self.caller.open(&ask("hi", true)).await);
        reader.until(kind).await;
        reader
    }

    async fn status(&self) -> Value {
        let answer = self.caller.get(&format!("/responses/{ID}")).await;
        answer.json()["status"].clone()
    }

    /// Waits until the run and its save are at their end.
    async fn ended(&self) {
        until(|| self.agent.open_runs() == 0 && !self.sessions.saved().is_empty()).await;
        self.caller.until_done(ID).await;
    }
}

#[tokio::test]
async fn test_cancellation_is_preserved_when_best_effort_save_fails() {
    let talk = talk(started());
    let error = Error::new(ErrorKind::Storage, "the disk is full");
    talk.sessions.fail_save(Some(error));
    drop(talk.read("response.output_text.delta").await);
    talk.ended().await;
    assert_eq!(talk.sessions.saved().len(), 1);
    assert_eq!(talk.status().await, "cancelled");
}

#[tokio::test]
async fn test_abandoned_stream_saves_partial_session() {
    let talk = talk(started());
    drop(talk.read("response.output_text.delta").await);
    talk.ended().await;
    assert_eq!(talk.sessions.state(ID, "runs"), Some(json!(1)));
    assert_eq!(talk.status().await, "cancelled");
}

/// A caller can stop an answer in the background and still read it.
async fn stop_in_background(act: Act, kind: &str) -> (Talk, Vec<Value>) {
    let talk = talk(act);
    let mut body = ask("hi", true);
    body["background"] = json!(true);
    let mut reader = Reader::new(talk.caller.open(&body).await);
    reader.until(kind).await;
    let path = format!("/responses/{ID}/cancel");
    let stopped = talk.caller.ask("POST", &path, "").await;
    assert_eq!(stopped.status(), 200);
    let mut rest = Vec::new();
    while let Some(event) = reader.next().await {
        rest.push(event);
    }
    talk.ended().await;
    (talk, rest)
}

fn assert_not_completed(events: &[Value]) {
    let mut kinds = events.iter().map(|event| &event["type"]);
    assert!(kinds.all(|kind| kind != "response.completed"), "{events:?}");
}

#[tokio::test]
async fn test_cancellation_signal_stops_streaming_without_completing() {
    let (talk, rest) = stop_in_background(started(), "response.output_text.delta").await;
    assert_not_completed(&rest);
    let deltas = rest.iter();
    assert_eq!(
        deltas
            .filter(|it| it["type"] == "response.output_text.delta")
            .count(),
        0
    );
    assert!(talk.sessions.get(ID).is_some());
    assert_eq!(talk.status().await, "cancelled");
}

#[tokio::test]
async fn test_cancellation_signal_during_close_drain_stops_completion() {
    let act = Act::Stream(text_updates("m", &["done"]));
    let talk = talk(act);
    // The run is over, and the session is not saved yet.
    talk.sessions.hold(true);
    let mut body = ask("hi", true);
    body["background"] = json!(true);
    let mut reader = Reader::new(talk.caller.open(&body).await);
    reader.until("response.output_text.delta").await;
    let path = format!("/responses/{ID}/cancel");
    let stop = talk.caller.ask("POST", &path, "");
    let free = async {
        until(|| !talk.sessions.saved().is_empty()).await;
        talk.sessions.hold(false);
    };
    tokio::join!(stop, free);
    let mut rest = Vec::new();
    while let Some(event) = reader.next().await {
        rest.push(event);
    }
    assert_not_completed(&rest);
    assert_eq!(talk.status().await, "cancelled");
}

#[tokio::test]
async fn test_cancellation_signal_preempts_stuck_agent_call() {
    let (talk, rest) = stop_in_background(Act::Wait(vec![]), "response.in_progress").await;
    assert_not_completed(&rest);
    assert_eq!(talk.agent.open_runs(), 0);
}

#[tokio::test]
async fn test_consumer_failure_cancels_agent_stream_driver_task() {
    // The host cannot write this address, so it stops the run in its middle.
    let bad = crate::support::content(json!({
        "type": "oauth_consent_request", "consent_link": "https://example.com/not-allowed",
    }));
    let talk = talk(Act::Wait(vec![
        agent_update(None, vec![text("first")]),
        agent_update(None, vec![bad]),
    ]));
    let reply = talk.caller.say("hi", true).await;
    assert_eq!(reply.answer()["status"], "failed");
    until(|| talk.agent.open_runs() == 0).await;
}

/// A caller that leaves an answer in the background does not stop it.
#[tokio::test]
async fn a_background_answer_goes_on_without_its_reader() {
    let gate = Arc::new(Semaphore::new(0));
    let last = Act::Stream(text_updates("m", &["done"]));
    let act = Act::Gate(
        text_updates("m", &["go "]),
        Arc::clone(&gate),
        Box::new(last),
    );
    let agent = agent(act);
    let host = host(&agent).responses(answers());
    let caller = Caller::local(host).with_header("x-agent-response-id", ID);
    let mut body = ask("hi", true);
    body["background"] = json!(true);
    let mut reader = Reader::new(caller.open(&body).await);
    reader.until("response.output_text.delta").await;
    drop(reader);
    gate.add_permits(1);
    assert_eq!(caller.until_done(ID).await["status"], "completed");
}

#[tokio::test]
async fn test_http_background_polling_and_unstored_stream_use_outer_response_id() {
    let gate = Arc::new(Semaphore::new(0));
    let done = || Act::Stream(vec![agent_update(None, vec![text("finished")])]);
    let agent = agent(Act::Gate(vec![], Arc::clone(&gate), Box::new(done()))).then(done());
    let caller = Caller::local(host(&agent));
    let more = json!({"store": true, "background": true});
    let pending = caller.say_with("long", false, more).await.json();
    let id = pending["id"].as_str().unwrap();
    assert!(["queued", "in_progress"].contains(&pending["status"].as_str().unwrap()));
    agent.until_open(1).await;
    gate.add_permits(1);
    let answer = caller.until_done(id).await;
    assert_eq!(answer["id"], id);
    assert_eq!(answer["status"], "completed");
    assert!(answer["output"].to_string().contains("finished"));
    let once = caller
        .say_with("one shot", true, json!({"store": false}))
        .await;
    once.complete();
    let missing = caller.get(&format!("/responses/{}", once.id())).await;
    assert_eq!(missing.status, 404);
}
