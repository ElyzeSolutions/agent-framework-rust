//! Failures at the service, and a stop at each moment.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{Act, Logs};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::{
    ID, TOKEN, Work, assert_done, assert_failed, begun, is_first, later, say, start, texts,
};
use crate::support::crash::Life;
use crate::support::local;
use crate::support::sessions::until;

fn failing(place: &str) -> Act {
    let error = format!("provider {place} failed for {TOKEN}");
    Act::Break(vec![], Error::new(ErrorKind::ChatClient, error))
}

#[tokio::test(start_paused = true)]
async fn test_provider_errors_cannot_reveal_private_token() {
    for place in ["submit", "poll", "save"] {
        let logs = Logs::start();
        let work = Work::new(Act::decide(move |request| {
            match (is_first(request), place) {
                (true, "submit") | (false, "poll") => failing(place),
                (true, _) => say(begun()),
                (false, _) => say(texts("done")),
            }
        }));
        if place == "save" {
            let error = Error::new(ErrorKind::Storage, format!("storage failed for {TOKEN}"));
            work.sessions.fail_save(Some(error));
        }
        let answer = work.run(json!({})).await;
        assert_failed(&answer, "An internal server error occurred.");
        assert!(!answer.to_string().contains(TOKEN));
        assert!(!logs.texts().join("\n").contains(TOKEN));
    }
}

/// Work that waits at one place. The gate opens it.
fn waits(place: &'static str, gate: &Arc<Semaphore>) -> Act {
    let gate = Arc::clone(gate);
    Act::decide(move |request| {
        let is_first = is_first(request);
        let answer = say(if is_first { begun() } else { texts("done") });
        if is_first == (place == "submit") && place != "sleep" {
            return Act::Gate(vec![], Arc::clone(&gate), Box::new(answer));
        }
        answer
    })
}

/// Starts the work and waits until it is at its place.
async fn at_place(work: &Work, place: &str) -> Life {
    let mut life = Life::new(work.host(), local());
    life.caller = life.caller.with_header("x-agent-response-id", ID);
    start(&life.caller, json!({})).await;
    match place {
        "submit" => work.agent.until_open(1).await,
        "sleep" => until(|| work.has_token()).await,
        _ => until(|| work.agent.requests().len() == 2 && work.agent.open_runs() == 1).await,
    }
    life
}

#[tokio::test]
async fn test_provider_background_observes_lifecycle_during_blocked_work() {
    for place in ["submit", "sleep", "poll"] {
        let logs = Logs::start();
        let work = Work::new(waits(place, &Arc::new(Semaphore::new(0))));
        let life = at_place(&work, place).await;
        let path = format!("/responses/{ID}/cancel");
        let stopped = life.caller.ask("POST", &path, "").await;
        assert_eq!(stopped.status(), 200);
        let answer = life.caller.until_done(ID).await;
        assert_eq!(answer["status"], "cancelled");
        until(|| work.agent.open_runs() == 0).await;
        assert_open(&work, place);
        let lines = logs.warnings().join("\n");
        let is_warned = lines.contains("remote work may continue");
        assert_eq!(is_warned, place == "submit", "{lines}");

        let work = Work::new(waits(place, &Arc::new(Semaphore::new(0))));
        let life = at_place(&work, place).await;
        let caller = life.caller.clone();
        life.end().await;
        let answer = caller.get(&format!("/responses/{ID}")).await.json();
        if place == "submit" {
            assert_failed(&answer, "cannot safely retry");
        } else {
            assert_eq!(answer["status"], "in_progress");
        }
        assert_eq!(work.agent.open_runs(), 0);
        assert_open(&work, place);
    }
}

/// The work is not complete, and the host knows its name only after it was saved.
fn assert_open(work: &Work, place: &str) {
    let firsts = work.agent.requests();
    assert_eq!(firsts.iter().filter(|it| is_first(it)).count(), 1);
    let state = work.state();
    if place == "submit" {
        assert_eq!(state, None);
        return;
    }
    let state = state.unwrap();
    assert_eq!(state["continuation_token"], json!({"response_id": TOKEN}));
    assert_eq!(state.get("completed"), None::<&Value>);
}

#[tokio::test]
async fn test_completed_provider_result_wins_simultaneous_shutdown() {
    let gate = Arc::new(Semaphore::new(0));
    let work = Work::new(waits("submit", &gate));
    let life = at_place(&work, "submit").await;
    // Both happen before the host can look again.
    gate.add_permits(1);
    life.end().await;
    let state = work.state().unwrap();
    assert_eq!(state["continuation_token"], json!({"response_id": TOKEN}));

    // An ended server starts nothing at the service.
    let work = Work::new(later(texts("done")));
    let life = Life::new(work.host(), local());
    let caller = life.caller.clone();
    life.end().await;
    let more = json!({"store": true, "background": true});
    let reply = caller.say_with("hello", false, more).await;
    assert_eq!(reply.status, 503);
    assert!(work.agent.requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_work_of_a_new_server_ends_as_usual() {
    let work = Work::new(later(texts("done")));
    assert_done(&work.run(json!({})).await);
}
