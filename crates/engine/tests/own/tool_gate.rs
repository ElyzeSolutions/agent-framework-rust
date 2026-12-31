//! A gate looks at a call before a person is asked. It can refuse or answer a call, and it can never approve one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{
    ClientInfo, GateAnswer, MiddlewareSet, Session, Tool, ToolCall, ToolGate,
};
use agent_framework_engine::{RunEnd, answer_to};
use agent_framework_testkit::{
    Events, FakeClient, Play, Played, StrictPairs, TestAgent, answer, contents, options, reloaded,
    results, say, tool,
};
use serde_json::json;

use super::{call, gives, with_conversation};

/// A gate from a function.
struct Gate<F>(F);

impl<F: Fn(&ToolCall) -> GateAnswer + Send + Sync> ToolGate for Gate<F> {
    fn check(&self, call: &ToolCall) -> GateAnswer {
        self.0(call)
    }
}

/// Refuses the tool with this name.
pub(super) fn refuses(name: &'static str) -> impl ToolGate {
    Gate(move |call: &ToolCall| {
        assert!(!call.is_approved());
        if call.tool().name() == name {
            GateAnswer::Refuse("not now".to_owned())
        } else {
            GateAnswer::Pass
        }
    })
}

fn guarded(name: &str) -> Tool {
    gives(name, "ran").needs_approval()
}

fn host() -> Tool {
    Tool::declaration("host", "", json!({"type": "object"}))
}

fn asked(played: &Played) -> Vec<Content> {
    let parts = contents(&played.response().messages).into_iter();
    let requests = parts.filter(|content| content.user_input_request);
    requests.cloned().collect()
}

fn yes(request: &Content) -> Message {
    let answer = request.to_approval_response(true).unwrap();
    Message::new(Role::USER, vec![answer])
}

/// An agent with a history of its own, or on a service that keeps the conversation. Both refuse broken pairs.
fn agent(
    has_service: bool,
    client: &FakeClient,
    tools: &[Tool],
    gate: impl ToolGate + 'static,
) -> TestAgent {
    let mut agent = if has_service {
        let info = ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        };
        TestAgent::new(&client.clone().with_info(info), tools)
    } else {
        TestAgent::with_history(client, tools).chat(StrictPairs)
    };
    agent.middleware = agent.middleware.with_gate(gate);
    agent
}

/// The rule holds only at the first call, as for a skill that the model loads then.
#[tokio::test]
async fn nobody_is_asked_about_a_call_that_a_gate_refused() {
    for has_service in [false, true] {
        for is_streamed in [false, true] {
            let on = |response| {
                if has_service {
                    with_conversation(response, "resp_1")
                } else {
                    response
                }
            };
            let client = FakeClient::new([
                on(answer(vec![call("1", "guarded")])),
                on(answer(vec![call("2", "guarded")])),
                on(say("done")),
            ]);
            let is_open = Arc::new(AtomicBool::new(false));
            let place = Arc::clone(&is_open);
            let gate = Gate(move |_: &ToolCall| {
                if place.swap(true, Ordering::SeqCst) {
                    GateAnswer::Pass
                } else {
                    GateAnswer::Refuse("load it first".to_owned())
                }
            });
            let tool = guarded("guarded");
            let agent = agent(has_service, &client, std::slice::from_ref(&tool), gate);
            let session = Session::new();
            let paused = agent.run(&session, ["go"], is_streamed).await;
            let second = client.requests().pop().unwrap();
            assert_eq!(results(second.messages.visible()), [("1", "load it first")]);
            let requests = asked(&paused);
            assert_eq!(requests.len(), 1, "a pass is no approval");
            assert_eq!(tool.call_count(), 0);

            // The person decided. The gate is not asked again.
            is_open.store(false, Ordering::SeqCst);
            let session = reloaded(&session);
            let played = agent.run(&session, [yes(&requests[0])], is_streamed).await;
            assert_eq!(played.response().text(), "done");
            assert_eq!(tool.call_count(), 1);
            assert!(!is_open.load(Ordering::SeqCst));
        }
    }
}

/// One call of the batch is refused, and the others run or wait. All results reach the model, each one once and in order.
#[tokio::test]
async fn a_refused_call_does_not_stop_the_question_about_the_others() {
    for has_service in [false, true] {
        for others in [
            &["open"][..],
            &["host"],
            &["open", "free"],
            &["free", "host"],
            &["host", "open"],
            &["open", "free", "host"],
        ] {
            let numbers = 2..2 + others.len();
            let ids: Vec<String> = numbers.map(|number| number.to_string()).collect();
            let mut calls = vec![call("1", "closed")];
            calls.extend(ids.iter().zip(others).map(|(id, name)| call(id, name)));
            let mut first = answer(calls);
            let mut last = say("done");
            if has_service {
                first = with_conversation(first, "resp_1");
                last = with_conversation(last, "resp_1");
            }
            let client = FakeClient::new([first, last]);
            let tools = [
                guarded("closed"),
                guarded("open"),
                gives("free", "ran"),
                host(),
            ];
            let agent = agent(has_service, &client, &tools, refuses("closed"));
            let session = Session::new();
            let paused = agent.run(&session, ["go"], true).await;
            let requests = asked(&paused);
            let waiting = others.iter().filter(|name| **name != "free").count();
            assert_eq!(requests.len(), waiting, "{others:?}");
            let answers = requests.iter().map(|request| {
                let result = answer_to(request, "ran");
                result.map_or_else(|| yes(request), |result| Message::tool(vec![result]))
            });
            let answers: Vec<Message> = answers.collect();
            let session = reloaded(&session);
            let played = agent.run(&session, answers, true).await;
            assert_eq!(played.response().text(), "done");
            let sent = client.requests().pop().unwrap();
            let mut expected = vec![("1", "not now")];
            expected.extend(ids.iter().map(|id| (id.as_str(), "ran")));
            let case = format!("{has_service} {others:?}");
            assert_eq!(results(sent.messages.visible()), expected, "{case}");
            assert_eq!(tools[0].call_count(), 0);
        }
    }
}

/// The answers of a gate take no place under the limit of tool calls. Only the unknown call does.
#[tokio::test]
async fn a_gate_sees_calls_of_the_host_and_of_free_tools_and_can_answer_them() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let names = Arc::clone(&seen);
    let gate = Gate(move |call: &ToolCall| {
        let name = call.tool().name();
        names
            .lock()
            .unwrap()
            .push(format!("{name} {}", call.context.call_id));
        GateAnswer::Answer(vec![Content::text(format!("known {name}"))])
    });
    let never = Gate(|_: &ToolCall| unreachable!("the first gate decided"));
    let calls = vec![call("1", "host"), call("2", "free"), call("3", "unknown")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let free = gives("free", "never");
    let events = Events::new();
    let play = Play::new(&client, options(&[host(), free.clone()]))
        .middleware(MiddlewareSet::new().with_gate(gate).with_gate(never))
        .config(|config| config.limits.tool_calls = 2.try_into().ok())
        .request(|request| request.observer = Some(Arc::new(events.clone())));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Answered);
    let sent = client.requests().pop().unwrap();
    let sent = results(sent.messages.visible());
    assert_eq!(sent[..2], [("1", "known host"), ("2", "known free")]);
    assert!(sent[2].1.contains("not found"));
    assert_eq!(*seen.lock().unwrap(), ["host 1", "free 2"]);
    assert_eq!(free.call_count(), 0);
    let events = events.names();
    let ended = events.iter().filter(|name| name.starts_with("tool ended"));
    assert_eq!(ended.count(), 3, "{events:?}");
}

/// A gate that breaks says nothing. So the call does not run, and nobody is asked.
#[tokio::test]
async fn a_gate_that_panics_lets_nothing_pass() {
    let client = FakeClient::new([answer(vec![call("1", "free")]), say("done")]);
    let free = gives("free", "never");
    let gate = Gate(|_: &ToolCall| panic!("SECRET"));
    let play = Play::new(&client, options(std::slice::from_ref(&free)))
        .middleware(MiddlewareSet::new().with_gate(gate));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Answered);
    let sent = client.requests().pop().unwrap();
    let text = results(sent.messages.visible())[0].1;
    assert!(text.contains("did not run") && !text.contains("SECRET"));
    assert_eq!(free.call_count(), 0);
}

#[tokio::test]
async fn a_gate_sees_the_arguments_as_the_tool_gets_them() {
    let work = tool("work", &["day"], |_| "ran".to_owned());
    let gate = Gate(|call: &ToolCall| match call.arguments.get("day") {
        Some(day) if day == "Sunday" => GateAnswer::Refuse("closed".to_owned()),
        _ => GateAnswer::Pass,
    });
    let day = |id: &str, day: &str| {
        let arguments = json!({"day": day}).as_object().cloned().unwrap();
        Content::function_call(id, "work", arguments)
    };
    let calls = vec![day("1", "Sunday"), day("2", "Monday")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let play =
        Play::new(&client, options(&[work])).middleware(MiddlewareSet::new().with_gate(gate));
    play.whole().await.unwrap();
    let sent = client.requests().pop().unwrap();
    assert_eq!(
        results(sent.messages.visible()),
        [("1", "closed"), ("2", "ran")]
    );
}
