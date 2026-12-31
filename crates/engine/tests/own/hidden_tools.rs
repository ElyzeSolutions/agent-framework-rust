//! The model calls a host tool that no request shows. The rules of the tool hold also when the request has no tools at all.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{GateAnswer, MiddlewareSet, Session, Tool, ToolCall, ToolGate};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{FakeClient, Play, answer, contents, options, results, say};

use super::{call, gives};

/// Counts the calls that it sees, and gives each one the same answer.
struct Counts {
    answer: GateAnswer,
    seen: Arc<Mutex<Vec<String>>>,
}

impl ToolGate for Counts {
    fn check(&self, call: &ToolCall) -> GateAnswer {
        assert!(call.is_for_host());
        self.seen.lock().unwrap().push(call.context.call_id.clone());
        self.answer.clone()
    }
}

/// Without a tool in the request, and with one that nobody calls.
fn each_way() -> impl Iterator<Item = (bool, Vec<Tool>)> {
    [false, true]
        .into_iter()
        .flat_map(|is_streamed| [vec![], vec![gives("other", "never")]].map(|on| (is_streamed, on)))
}

/// The contents that wait for the caller.
fn waiting(messages: &[Message]) -> Vec<Content> {
    let all = contents(messages).into_iter();
    all.filter(|content| content.user_input_request)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_gate_sees_the_call_and_can_refuse_it() {
    for (is_streamed, tools) in each_way() {
        let hidden = gives("hidden", "never");
        let client = FakeClient::new([answer(vec![call("1", "hidden")]), say("done")]);
        let seen = Arc::default();
        let gate = Counts {
            answer: GateAnswer::Refuse("not now".to_owned()),
            seen: Arc::clone(&seen),
        };
        let play = Play::new(&client, options(&tools))
            .config(|config| config.host_tools.push(hidden.clone()))
            .middleware(MiddlewareSet::new().with_gate(gate));
        let played = play.run(is_streamed).await;
        assert_eq!(*seen.lock().unwrap(), ["1"], "{} tools", tools.len());
        assert_eq!(waiting(&played.response().messages), []);
        let sent = client.requests().pop().unwrap();
        assert_eq!(results(sent.messages.visible()), [("1", "not now")]);
        assert_eq!(played.response().messages.last().unwrap().text(), "done");
        assert_eq!(hidden.call_count(), 0);
    }
}

#[tokio::test]
async fn a_person_is_asked_before_the_caller_gets_the_call() {
    for (is_streamed, tools) in each_way() {
        let guarded = gives("guarded", "never").needs_approval();
        let client = FakeClient::new([answer(vec![call("1", "guarded")])]);
        let session = Session::new();
        let play = || {
            Play::new(&client, options(&tools))
                .config(|config| config.host_tools.push(guarded.clone()))
                .session(&session)
        };
        let first = play().run(is_streamed).await;
        let [request] = waiting(&first.response().messages).try_into().unwrap();
        let body = request.as_approval_request().unwrap();
        assert_eq!(body.function_call.as_function_call().unwrap().call_id, "1");

        let yes = request.to_approval_response(true).unwrap();
        let yes = Message::new(Role::USER, vec![yes]);
        let second = play().messages(vec![yes]).run(is_streamed).await;
        let [released] = waiting(&second.response().messages).try_into().unwrap();
        assert_eq!(released.as_function_call().unwrap().call_id, "1");
        assert_eq!(second.end.unwrap().end, RunEnd::Paused);
        assert_eq!((guarded.call_count(), client.calls()), (0, 1));
    }
}

/// A caller that looks for the calls that wait for it must also find this one.
#[tokio::test]
async fn a_free_call_is_marked_for_the_caller() {
    for (is_streamed, tools) in each_way() {
        let hidden = gives("hidden", "never");
        let client = FakeClient::new([answer(vec![call("1", "hidden")])]);
        let play = Play::new(&client, options(&tools))
            .config(|config| config.host_tools.push(hidden.clone()));
        let played = play.run(is_streamed).await;
        let [call] = waiting(&played.response().messages).try_into().unwrap();
        assert_eq!(call.as_function_call().unwrap().call_id, "1");
        assert_eq!((hidden.call_count(), client.calls()), (0, 1));
    }
}

/// As in Python: without tools in the request, a call that nobody knows goes back as it is.
#[tokio::test]
async fn an_unknown_call_alone_goes_back_to_the_caller_as_it_is() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([answer(vec![call("1", "gone")])]);
        let play = Play::new(&client, options(&[])).config(|config| {
            config.host_tools.push(gives("hidden", "never"));
            config.stops_on_unknown_tool = true;
        });
        let played = play.run(is_streamed).await;
        let messages = &played.response().messages;
        assert_eq!(contents(messages).len(), 1);
        assert_eq!((waiting(messages).len(), client.calls()), (0, 1));
        assert_eq!(played.end.unwrap().end, RunEnd::Paused);
    }
}
