//! The parts of the Python tests for "every host" that belong to the two hosts of this crate.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry_hosting::{
    AgentSource, FoundryServer, InvalidHostedRequest, ParsedAgentRequest, Protocol,
};
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost, ResponsesRequest};
use agent_framework_testkit::{ActingAgent, Logs, in_time};
use serde_json::json;

use crate::support::flows::{Flows, Notes, counter, flow};
use crate::support::gated::{FAILING, Gated, assert_locked};
use crate::support::sessions::{Sessions, until};
use crate::support::{Caller, Reader, host_of, local, map, says};

const SECRET: &str = "library detail that the caller must not see";
const REASON: &str = "The ticket ID is missing.";

fn refusal() -> Error {
    InvalidHostedRequest::new(REASON).into()
}

fn secret() -> Error {
    Error::new(ErrorKind::InvalidValue, SECRET)
}

fn agent_host(agent: &ActingAgent) -> ResponsesHost {
    let host = crate::support::host(agent).history(HistorySource::Agent);
    host.sessions(Arc::new(Sessions::default()))
}

#[tokio::test]
async fn a_second_request_for_a_busy_conversation_is_refused_at_once() {
    for stream in [false, true] {
        for gated in Gated::both() {
            let more = || json!({"conversation": "conv_busy", "stream": stream});
            let other = async {
                gated.started(1).await;
                assert_locked(&gated.post("second", more()).await);
                // Another user has a conversation of its own with this name.
                assert_eq!(gated.runs.all(), ["first"]);
                gated.open();
            };
            let (first, ()) = tokio::join!(gated.post("first", more()), other);
            first.complete();
            gated.post("second", more()).await.complete();
            assert_eq!(gated.runs.all(), ["first", "second"]);
        }
    }
}

#[tokio::test]
async fn a_failed_turn_leaves_the_conversation_free() {
    for gated in Gated::both() {
        let more = || json!({"conversation": "conv_failed"});
        let failed = gated.post(FAILING, more()).await;
        assert_eq!(failed.answer()["status"], "failed");
        assert_ne!(gated.post("second", more()).await.status, 400);
    }
}

#[tokio::test]
async fn a_reader_that_leaves_frees_the_conversation() {
    for reads in [0, 1] {
        for gated in Gated::both() {
            let mut body =
                map(json!({"input": "first", "conversation": "conv_left", "stream": true}));
            body.insert("agent_session_id".to_owned(), json!("sandbox"));
            let mut reader = Reader::new(gated.caller.open(&json!(body)).await);
            for _ in 0..reads {
                reader.next().await.unwrap();
            }
            drop(reader);
            in_time(async {
                let more = || json!({"conversation": "conv_left"});
                while gated.post("second", more()).await.status == 400 {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await;
        }
    }
}

/// The caller learns the reason of a refusal, and nothing of another error.
#[tokio::test]
async fn an_error_of_the_parser_or_of_the_factory_shows_only_a_refusal() {
    for (error, is_shown) in [(refusal as fn() -> Error, true), (secret, false)] {
        for stream in [false, true] {
            let agent = says("unused");
            let factory = AgentSource::from_factory(move |_: Arc<ResponsesRequest>| async move {
                Err::<ActingAgent, _>(error())
            });
            let flows = [
                Flows::new(|| flow(&counter(&Notes::default()))).parse(move |_| Err(error())),
                Flows::made_by(move |_| Box::pin(std::future::ready(Err(error())))),
            ];
            let parser = agent_host(&agent)
                .parse_input(move |_| async move { Err::<ParsedAgentRequest, _>(error()) });
            let callers = [
                Caller::local(parser),
                Caller::local(host_of(factory).sessions(Arc::new(Sessions::default()))),
                flows[0].caller().0,
                flows[1].caller().0,
            ];
            for (index, caller) in callers.into_iter().enumerate() {
                let logs = Logs::start();
                let reply = caller.say("hello", stream).await;
                assert!(!reply.body.contains(SECRET), "{index}");
                assert!(!logs.texts().join("\n").contains(SECRET), "{index}");
                let (code, message) = reply.failure();
                assert_eq!(
                    code == "invalid_prompt" && message == REASON,
                    is_shown,
                    "{index} {message}"
                );
            }
            assert_eq!(agent.requests().len(), 0);
        }
    }
}

#[tokio::test]
async fn a_factory_gets_the_request() {
    let seen = Notes::default();
    let notes = seen.clone();
    let flows = Flows::made_by(move |request| {
        notes.add(request.input_text());
        Box::pin(std::future::ready(Ok(flow(&crate::support::flows::says(
            vec![],
            false,
        )))))
    });
    flows.caller().say("for the workflow").await.complete();
    let notes = seen.clone();
    let source = AgentSource::from_factory(move |request: Arc<ResponsesRequest>| {
        notes.add(request.input_text());
        async { Result::Ok(says("hi")) }
    });
    let host = host_of(source).sessions(Arc::new(Sessions::default()));
    Caller::local(host)
        .say("for the agent", false)
        .await
        .complete();
    assert_eq!(seen.all(), ["for the workflow", "for the agent"]);
}

async fn assert_steps_in_order(host: impl Protocol) {
    let steps = Notes::default();
    let count = Arc::new(AtomicUsize::new(0));
    let add = |server: FoundryServer, name: &'static str| {
        let (steps, count) = (steps.clone(), Arc::clone(&count));
        server.on_shutdown(move || async move {
            count.fetch_add(1, Ordering::SeqCst);
            steps.add(name);
            Ok(())
        })
    };
    let server = FoundryServer::from(local()).with(host).unwrap();
    let server = ["first", "second"].into_iter().fold(server, add);
    let (_router, end) = server.into_parts();
    in_time(end).await;
    until(|| count.load(Ordering::SeqCst) == 2).await;
    assert_eq!(steps.all(), ["first", "second"]);
}

#[tokio::test]
async fn the_steps_of_a_shutdown_run_in_their_order() {
    assert_steps_in_order(agent_host(&says("hi"))).await;
    assert_steps_in_order(Flows::counting().host()).await;
}

/// The old states of a conversation stay, unless the program does not want them. Then only the last turn and the one before it stay.
#[tokio::test]
async fn a_workflow_keeps_its_old_states() {
    for (deletes_old, kept) in [(None, 3), (Some(true), 2)] {
        let flows = Flows::counting().with(move |host| match deletes_old {
            Some(is_on) => host.delete_old(is_on),
            None => host,
        });
        let caller = flows.caller();
        let ticket = |text: &str| json!({"text": text}).to_string();
        let first = caller.say(ticket("one")).await;
        first.complete();
        let second = caller.follow(ticket("two"), &first).await;
        second.complete();
        caller.follow(ticket("three"), &second).await.complete();
        assert_eq!(flows.states.find("response-").await.len(), kept);
    }
}

#[test]
fn a_workflow_needs_a_limit_for_its_stored_output() {
    let flows = Flows::counting().with(|host| host.stored_output(0));
    let error = FoundryServer::from(local()).with(flows.host()).unwrap_err();
    assert!(
        error.message().contains("limit of the stored output"),
        "{error}"
    );
}

#[tokio::test]
async fn a_good_answer_has_no_error() {
    for stream in [false, true] {
        for gated in Gated::both() {
            let reply = gated.post("hello", json!({"stream": stream})).await;
            assert_eq!(reply.answer()["error"], json!(null));
            assert!(!reply.body.contains("event: error"));
            reply.complete();
        }
    }
}
