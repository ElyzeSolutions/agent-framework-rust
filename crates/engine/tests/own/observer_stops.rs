//! The observer can end the run at each event. What it knows and what the session knows stay complete.

use std::sync::Arc;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Error, Message, Result};
use agent_framework_core::{
    BoxFuture, Compaction, CompactionStrategy, RunEvent, Session, Tool, keys,
};
use agent_framework_engine::answer_to;
use agent_framework_testkit::{
    Events, FakeClient, TestAgent, answer, contents, reloaded, results, say,
};
use serde_json::json;

use super::recovery::{calls_on, storing};
use super::tool_gate::refuses;
use super::{call, gives, with_conversation};

/// Keeps all messages.
struct KeepAll;

impl CompactionStrategy for KeepAll {
    fn name(&self) -> &'static str {
        "keep all"
    }

    fn compact<'a>(&'a self, _: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(Ok(false)))
    }
}

fn count(events: &Events, start: &str) -> usize {
    let names = events.names();
    names.iter().filter(|name| name.starts_with(start)).count()
}

/// Each start has its end, wherever the observer says stop, and no tool runs behind a stop.
#[tokio::test]
async fn each_start_has_an_end_for_each_place_of_a_stop() {
    for is_service in [false, true] {
        for stop in 1..60_usize {
            let on = |answer, id| {
                if is_service {
                    with_conversation(answer, id)
                } else {
                    answer
                }
            };
            let client = FakeClient::new([
                on(
                    answer(vec![
                        call("1", "work"),
                        call("2", "gone"),
                        call("3", "refused"),
                    ]),
                    "resp_1",
                ),
                on(say("done"), "resp_2"),
                on(say("done"), "resp_3"),
            ]);
            let seen = std::sync::atomic::AtomicUsize::new(0);
            let events = Events::new().stop_when(move |_| {
                let number = seen.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
                (number == stop).then(|| Error::other("stop"))
            });
            let work = gives("work", "ok");
            let tools = &[work.clone(), gives("refused", "never")];
            let mut agent = if is_service {
                TestAgent::new(&storing(client.clone()), tools)
            } else {
                TestAgent::with_history(&client, tools).each_call()
            };
            agent.compaction = Compaction::new(KeepAll);
            agent.middleware = agent.middleware.clone().with_gate(refuses("refused"));
            let mut watched = agent.clone();
            watched.observer = Some(Arc::new(events.clone()));
            let session = Session::new();
            let end = watched.run(&session, ["go"], false).await.end;
            for kind in ["model", "tool", "compaction"] {
                let started = count(&events, &format!("{kind} started"));
                let ended = count(&events, &format!("{kind} ended"));
                assert_eq!(started, ended, "stop at {stop}: {:?}", events.names());
            }
            if end.is_ok() {
                assert!(events.all().len() < stop);
                assert!(count(&events, "compaction") > 0);
                break;
            }
            assert_eq!(end.unwrap_err().to_string(), "stop");

            // The next run of a program that started again can go on, and each call has one result at the service.
            let session = reloaded(&session);
            let next = agent.run(&session, ["next"], false).await.end;
            next.unwrap_or_else(|error| panic!("stop at {stop}: {error}"));
            assert!(work.call_count() <= 1, "stop at {stop}");
            if is_service && client.requests().len() > 1 {
                let requests = client.requests();
                let sent = requests.iter().flat_map(|one| {
                    let results = results(one.messages.visible()).into_iter();
                    results.map(|(id, _)| id.to_owned()).collect::<Vec<_>>()
                });
                let mut sent: Vec<String> = sent.collect();
                sent.sort_unstable();
                assert_eq!(
                    sent,
                    ["1", "2", "3"],
                    "stop at {stop}: {:?}",
                    events.names()
                );
            }
        }
    }
}

/// The program saves the session at each change, and it ends directly after the save of an answer.
#[tokio::test]
async fn a_session_saved_after_an_answer_has_its_calls() {
    for is_each_call in [false, true] {
        let calls = vec![call("1", "work")];
        let first = if is_each_call {
            answer(calls)
        } else {
            calls_on(Some("resp_1"), calls)
        };
        let client = FakeClient::new([first, say("done"), say("done")]);
        let tools = [gives("work", "ok")];
        let agent = if is_each_call {
            TestAgent::with_history(&client, &tools).each_call()
        } else {
            TestAgent::new(&storing(client.clone()), &tools)
        };
        let session = Session::new();
        let saved = Arc::new(std::sync::Mutex::new(None));
        let (keep, own) = (Arc::clone(&saved), session.clone());
        let observer = Events::new().stop_when(move |event| {
            if matches!(event, RunEvent::SessionChanged) {
                let mut saved = keep.lock().unwrap();
                saved.get_or_insert_with(|| reloaded(&own));
            }
            None
        });
        let mut watched = agent.clone();
        watched.observer = Some(Arc::new(observer));
        watched.run(&session, ["go"], false).await.end.unwrap();
        let saved = saved.lock().unwrap().take().unwrap();
        agent.run(&saved, ["next"], false).await.end.unwrap();
        let sent = client.requests().pop().unwrap();
        let sent = results(sent.messages.visible());
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "1");
    }
}

/// The caller answers its calls itself, so the session must not have an answer to them.
#[tokio::test]
async fn a_call_of_the_host_gets_only_the_answer_of_the_host() {
    for has_tools in [false, true] {
        for is_each_call in [false, true] {
            let host = Tool::declaration("host", "", json!({"type": "object"}));
            let calls = vec![call("1", "host")];
            let first = if is_each_call {
                answer(calls)
            } else {
                calls_on(Some("resp_1"), calls)
            };
            let client = FakeClient::new([first, say("done")]);
            let tools: &[Tool] = if has_tools { &[host] } else { &[] };
            let agent = if is_each_call {
                TestAgent::with_history(&client, tools).each_call()
            } else {
                TestAgent::new(&storing(client.clone()), tools)
            };
            let session = Session::new();
            let paused = agent.run(&session, ["go"], false).await;
            assert!(!session.contains(keys::OPEN_BATCH));
            let parts = contents(&paused.response().messages);
            let question: Vec<&Content> = parts
                .into_iter()
                .filter(|one| one.as_function_call().is_some())
                .collect();
            let answer = answer_to(question[0], "from the host").unwrap();
            let input = [Message::tool(vec![answer])];
            let session = reloaded(&session);
            agent.run(&session, input, false).await.end.unwrap();
            let sent = client.requests().pop().unwrap();
            let sent = results(sent.messages.visible());
            assert_eq!(sent, [("1", "from the host")]);
        }
    }
}

/// The service has the answer, also when the program runs the calls itself and the observer stops the run then.
#[tokio::test]
async fn the_session_follows_the_service_before_a_stop_without_the_loop() {
    let client = FakeClient::new([with_conversation(say("hi"), "resp_2")]);
    let events = Events::new().stop_when(|event| {
        matches!(event, RunEvent::ModelCallEnded { .. }).then(|| Error::other("stop"))
    });
    let mut agent = TestAgent::new(&client, &[]).config(|config| config.is_enabled = false);
    agent.observer = Some(Arc::new(events));
    let session = Session::new();
    session.set_service_id(Some("resp_1".into()));
    agent.run(&session, ["go"], false).await.end.unwrap_err();
    assert_eq!(session.service_id(), Some(json!("resp_2")));
}
