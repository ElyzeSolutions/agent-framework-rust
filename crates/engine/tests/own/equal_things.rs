//! Two things that look equal are not always the same thing. A provider can use a `call_id` again, and a person can say a text again.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Content, Error, Message, Role};
use agent_framework_core::{RunEvent, Session, Tool, ToolCall, ToolError, from_fn, keys};
use agent_framework_engine::{RunInput, answer_to};
use agent_framework_testkit::{
    Events, FakeClient, Fault, Play, TestAgent, answer, contents, describe, options,
    recorded_results, reloaded, results, say,
};
use serde_json::json;

use super::recovery::{calls_on, storing};
use super::{call, gives, with_conversation};

fn named(mut content: Content, id: &str) -> Content {
    if let Some(call) = content.as_function_call_mut() {
        call.id = Some(id.to_owned());
    } else {
        content.as_function_result_mut().unwrap().id = Some(id.to_owned());
    }
    content
}

fn decided(request: &Content) -> Message {
    let answer = request.to_approval_response(true).unwrap();
    Message::new(Role::USER, vec![answer])
}

/// The session of a run that failed and left this result.
fn with_record(result: Content) -> Session {
    let session = Session::new();
    let messages = [Message::tool(vec![result])];
    let run = json!({"input_messages": [], "request_keys": [], "messages": messages});
    session.set(keys::SETTLEMENT, json!({ "runs": [run] }));
    session
}

/// Without a framework id, one result of the record stands for one result of the caller.
#[test]
fn one_saved_result_takes_the_place_of_one_result() {
    let result = |text: &str| Content::function_result("shared", text);
    let session = with_record(named(result("old"), "old"));
    let input = vec![
        Message::tool(vec![result("old")]),
        Message::tool(vec![result("new")]),
    ];
    let input = RunInput::read(&session, input).unwrap();
    assert_eq!(results(&input.new), [("shared", "new")]);
}

#[test]
fn a_decision_about_another_call_under_a_saved_provider_id_is_new() {
    let session = with_record(named(Content::function_result("shared", "old"), "old"));
    let ask = |id: &str| {
        let request = Content::approval_request(id, named(call("shared", "work"), id));
        decided(&request)
    };
    let input = RunInput::read(&session, vec![ask("old"), ask("new")]).unwrap();
    assert_eq!(input.new, [ask("new")]);
}

/// Results without an id close the calls that no other result names.
#[tokio::test]
async fn a_result_without_an_id_closes_a_call_that_no_other_result_names() {
    let (first, second) = (gives("first", "one"), gives("second", "two"));
    let client = FakeClient::new([
        answer(vec![
            named(call("shared", "first"), "a"),
            named(call("shared", "second"), "b"),
            Content::function_result("shared", "two"),
            named(Content::function_result("shared", "one"), "a"),
        ]),
        say("never"),
    ]);
    let tools = [first.clone(), second.clone()];
    Play::new(&client, options(&tools)).whole().await.unwrap();
    assert_eq!((first.call_count(), second.call_count()), (0, 0));
    assert_eq!(client.calls(), 1);
}

/// The history lost the answer with the call. An older call with the same `call_id` and without a framework id is no copy of it.
#[tokio::test]
async fn an_older_call_does_not_hide_that_the_history_lost_a_call() {
    let work = gives("work", "ok").needs_approval();
    let client = FakeClient::new([answer(vec![call("shared", "work")]), say("done")]);
    let agent = TestAgent::with_history(&client, &[work]);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let messages = [
        Message::user("before"),
        Message::new(Role::ASSISTANT, vec![call("shared", "work")]),
        Message::tool(vec![Content::function_result("shared", "old")]),
        Message::assistant("earlier"),
    ];
    session.set(keys::HISTORY, json!({ "messages": messages }));
    let requests = contents(&paused.response().messages);
    let input = vec![decided(requests[1])];
    agent.run(&session, input, false).await.end.unwrap();
    let sent = client.requests().pop().unwrap();
    let expected = [
        "user:text:before",
        "assistant:function_call:shared",
        "tool:function_result:shared",
        "assistant:text:earlier",
        "assistant:function_call:shared",
        "tool:function_result:shared",
    ];
    assert_eq!(describe(sent.messages.visible()), expected);
}

/// A tool can ask two questions about one call.
#[tokio::test]
async fn two_requests_for_one_call_are_both_shown() {
    let asks = from_fn(|call: &mut ToolCall, _| {
        let id = call.context.id.clone();
        let requests = ["one", "two"].map(|name| {
            let own = named(super::call(&call.context.call_id, "work"), &id);
            Content::approval_request(name, own)
        });
        Box::pin(async move { Err(ToolError::NeedsInput(requests.to_vec())) })
    });
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let calls = vec![call("1", "work"), call("2", "host")];
    let client = FakeClient::new([answer(calls)]);
    let tools = [gives("work", "ok"), host];
    let middleware = agent_framework_core::MiddlewareSet::new().with_tool(asks);
    let end = Play::new(&client, options(&tools))
        .middleware(middleware)
        .whole()
        .await
        .unwrap();
    let parts = contents(&end.response.messages);
    let requests = parts.iter().filter_map(|one| one.as_approval_request());
    let ids: Vec<&str> = requests.map(|request| request.id.as_str()).collect();
    assert_eq!(ids, ["one", "two"]);
}

/// The service ran one call itself. Its result is not sent back when the others have their answers.
#[tokio::test]
async fn a_pause_does_not_keep_a_result_of_the_service() {
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let client = storing(FakeClient::new([
        calls_on(
            Some("resp_1"),
            vec![
                call("remote", "lookup"),
                Content::function_result("remote", "known"),
                call("1", "asks"),
                call("2", "host"),
                call("3", "work"),
            ],
        ),
        with_conversation(say("done"), "resp_2"),
    ]));
    let tools = [
        gives("asks", "yes").needs_approval(),
        gives("work", "ok"),
        host,
    ];
    let agent = TestAgent::new(&client, &tools);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let parts = contents(&paused.response().messages);
    let request = parts.iter().find(|one| one.as_approval_request().is_some());
    let question = parts.iter().find(|one| {
        one.user_input_request
            && one
                .as_function_call()
                .is_some_and(|call| call.name == "host")
    });
    let answers = vec![
        decided(request.unwrap()),
        Message::tool(vec![answer_to(question.unwrap(), "from the host").unwrap()]),
    ];
    let session = reloaded(&session);
    agent.run(&session, answers, false).await.end.unwrap();
    let sent = client.requests().pop().unwrap();
    let mut sent = results(sent.messages.visible());
    sent.sort_unstable();
    assert_eq!(sent, [("1", "yes"), ("2", "from the host"), ("3", "ok")]);
}

/// What waited beside a partial answer goes to the service with the first request, and not again after a later failure.
#[tokio::test]
async fn a_message_that_waited_is_sent_one_time() {
    let tools = [
        gives("one", "a").needs_approval(),
        gives("two", "b").needs_approval(),
        gives("later", "c"),
    ];
    let client = storing(FakeClient::new([
        calls_on(Some("resp_1"), vec![call("1", "one"), call("2", "two")]),
        calls_on(Some("resp_2"), vec![call("3", "later")]),
        with_conversation(say("done"), "resp_3"),
    ]));
    let agent = TestAgent::new(&client, &tools);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let parts = contents(&paused.response().messages).into_iter();
    let requests: Vec<Content> = parts
        .filter(|one| one.as_approval_request().is_some())
        .cloned()
        .collect();
    let partial = vec![decided(&requests[0]), Message::user("also this")];
    agent.run(&session, partial, false).await.end.unwrap();
    // It stops when the result of the last tool is in the session, and no request has it.
    let started = AtomicUsize::new(0);
    let observer = Events::new().stop_when(move |event| {
        if matches!(event, RunEvent::ToolStarted { .. }) {
            started.fetch_add(1, Ordering::AcqRel);
        }
        let is_last = started.load(Ordering::Acquire) == 3;
        (is_last && matches!(event, RunEvent::SessionChanged)).then(|| Error::other("full"))
    });
    let mut watched = agent.clone();
    watched.observer = Some(Arc::new(observer));
    let rest = vec![decided(&requests[1])];
    let session = reloaded(&session);
    watched.run(&session, rest, false).await.end.unwrap_err();
    let session = reloaded(&session);
    agent.run(&session, ["next"], false).await.end.unwrap();
    let requests = client.requests();
    let messages = requests.iter().flat_map(|one| one.messages.visible());
    let also = messages.filter(|message| message.text() == "also this");
    assert_eq!(also.count(), 1);
    let sent = requests.iter().flat_map(|one| {
        let results = results(one.messages.visible()).into_iter();
        results.map(|(id, _)| id.to_owned()).collect::<Vec<_>>()
    });
    assert_eq!(sent.collect::<Vec<_>>(), ["1", "2", "3"]);
}

/// The observer stops the run after the service gave calls. The next run answers them, and the partial run is complete too.
#[tokio::test]
async fn calls_of_an_accepted_answer_get_results_when_the_observer_fails() {
    for is_each_call in [false, true] {
        for is_reloaded in [false, true] {
            let calls = vec![call("1", "work")];
            let first = if is_each_call {
                answer(calls)
            } else {
                calls_on(Some("resp_1"), calls)
            };
            let client = FakeClient::new([first, say("done")]);
            let work = gives("work", "ok");
            let tools = std::slice::from_ref(&work);
            let agent = if is_each_call {
                TestAgent::with_history(&client, tools).each_call()
            } else {
                TestAgent::new(&storing(client.clone()), tools)
            };
            let observer = Events::new().stop_when(|event| {
                matches!(event, RunEvent::ModelCallEnded { index: 1, .. })
                    .then(|| Error::other("full"))
            });
            let mut watched = agent.clone();
            watched.observer = Some(Arc::new(observer));
            let session = Session::new();
            let error = watched.run(&session, ["go"], false).await.end.unwrap_err();
            let made = agent_framework_testkit::partial(&error).messages;
            assert_eq!(results(&made).len(), 1);
            assert_eq!(recorded_results(&session).len(), 1);
            let session = if is_reloaded {
                reloaded(&session)
            } else {
                session
            };
            agent.run(&session, ["next"], false).await.end.unwrap();
            assert_eq!(work.call_count(), 0);
            let sent = client.requests().pop().unwrap();
            assert_eq!(results(sent.messages.visible()).len(), 1);
            assert!(!session.contains(keys::OPEN_BATCH));
        }
    }
}

/// One of two calls under one `call_id` has an unknown name. Each result says to which call it belongs.
#[tokio::test]
async fn each_result_names_its_call() {
    let client = FakeClient::new([
        answer(vec![call("shared", "gone"), call("shared", "work")]),
        say("done"),
    ]);
    let tools = [gives("work", "ok")];
    Play::new(&client, options(&tools)).whole().await.unwrap();
    let sent = client.requests().pop().unwrap();
    let parts = contents(sent.messages.visible());
    let calls = parts.iter().filter_map(|one| one.as_function_call());
    let calls: Vec<_> = calls.map(|call| call.id.clone()).collect();
    let answers = parts.iter().filter_map(|one| one.as_function_result());
    let answers: Vec<_> = answers.map(|result| result.id.clone()).collect();
    assert_eq!(calls, answers);
    assert!(calls[0].is_some());
}

/// The host leaves the framework id out. The result is kept after a failure, and it comes one time.
#[tokio::test]
async fn a_result_of_the_host_without_an_id_is_sent_one_time_after_a_failure() {
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let client = storing(FakeClient::new([
        calls_on(Some("resp_1"), vec![call("1", "asks"), call("2", "host")]),
        with_conversation(say("done"), "resp_2"),
    ]));
    let tools = [gives("asks", "yes").needs_approval(), host];
    let agent = TestAgent::new(&client, &tools);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let parts = contents(&paused.response().messages);
    let request = parts.iter().find(|one| one.as_approval_request().is_some());
    let input = vec![
        decided(request.unwrap()),
        Message::tool(vec![Content::function_result("2", "from the host")]),
    ];
    let broken = agent.clone().chat(Fault::at([1, 2]));
    broken.run(&session, input, false).await.end.unwrap_err();
    let session = reloaded(&session);
    agent.run(&session, ["next"], false).await.end.unwrap();
    let sent = client.requests().pop().unwrap();
    let mut sent = results(sent.messages.visible());
    sent.sort_unstable();
    assert_eq!(sent, [("1", "yes"), ("2", "from the host")]);
}

/// The history lost an old call and has its result. The result does not answer a new call with the same `call_id`, so the new call
/// still waits, and the model does not see it.
#[tokio::test]
async fn an_old_result_does_not_answer_a_call_that_waits() {
    let work = gives("work", "ok").needs_approval();
    let client = FakeClient::new([answer(vec![call("shared", "work")]), say("done")]);
    let agent = TestAgent::with_history(&client, std::slice::from_ref(&work));
    let session = Session::new();
    agent.run(&session, ["go"], false).await.end.unwrap();
    let old = named(Content::function_result("shared", "old"), "old");
    let mut messages = agent_framework_testkit::saved_history(&session);
    messages.push(Message::tool(vec![old]));
    session.set(keys::HISTORY, json!({ "messages": messages }));
    agent.run(&session, ["what now"], false).await.end.unwrap();
    let sent = client.requests().pop().unwrap();
    let parts = contents(sent.messages.visible());
    assert!(parts.iter().all(|one| one.as_function_call().is_none()));
    let waiting = agent_framework_engine::pending_approvals(&session).unwrap();
    assert_eq!((waiting.len(), work.call_count()), (1, 0));
}
