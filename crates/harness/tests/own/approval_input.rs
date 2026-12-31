//! What a person writes beside a decision, or in the place of one. The model gets it one time, behind the results.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Content, Error, ErrorKind, Message, Role};
use agent_framework_core::{
    AgentContext, AgentExt as _, Halt, MiddlewareSet, StopToken, Tool, ToolError, from_fn,
};
use agent_framework_harness::ToolApproval;
use agent_framework_testkit::{Fault, in_time, restored};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

use crate::talk::{Talk, approvals, empty_call, guarded, names, no, user, yes};

fn text(text: &str) -> Content {
    Content::text(text)
}

fn both() -> [Content; 2] {
    [empty_call("1", "a"), empty_call("2", "b")]
}

/// The texts and the kinds of the other parts, without the calls and without what belongs to a decision.
fn parts(messages: &[Message]) -> Vec<String> {
    let contents = messages.iter().flat_map(|message| &message.contents);
    let shown = contents.filter_map(|content| match content.as_text() {
        Some(text) => Some(text.to_owned()),
        None if content.as_function_call().is_some() => None,
        None if content.type_name().contains("approval") => None,
        None => Some(content.type_name().to_owned()),
    });
    shown.collect()
}

fn count(messages: &[Message], text: &str) -> usize {
    let parts = parts(messages);
    parts.iter().filter(|part| *part == text).count()
}

/// Nothing waits in the session any more.
fn is_empty(talk: &Talk) {
    let state = talk.state("tool_approval");
    assert_eq!(state.get("waiting_input"), None);
}

#[tokio::test]
async fn each_text_and_file_beside_a_decision_reaches_the_model_once_and_in_order() {
    for is_streamed in [false, true] {
        let tools = [guarded("a", "a"), guarded("b", "b"), guarded("c", "c")];
        let mut talk = Talk::new(tools.clone(), ToolApproval::new()).streamed(is_streamed);
        talk.calls(["a", "b", "c"].map(|name| empty_call(name, name)));
        let a = approvals(&talk.run("go").await).remove(0);
        talk.session = restored(&talk.session);
        let image = Content::data([1, 2, 3], "image/png");
        // One text is before the decision, one is behind it, and one is a message of its own.
        let first = vec![
            user(vec![text("one"), yes(&a), text("two"), image]),
            Message::user("three"),
        ];
        let b = approvals(&talk.run(first).await).remove(0);
        talk.session = restored(&talk.session);
        let second = user(vec![no(&b), text("use the other folder")]);
        let c = approvals(&talk.run(second).await).remove(0);
        assert_eq!(names(std::slice::from_ref(&c)), ["c"]);
        assert_eq!(talk.client.calls(), 1);
        talk.session = restored(&talk.session);
        talk.says("done").says("later");
        talk.goes(user(vec![yes(&c), text("four")])).await;
        let mut expected = vec!["go"];
        expected.extend(["function_result"; 3]);
        expected.extend([
            "one",
            "two",
            "data",
            "three",
            "use the other folder",
            "four",
        ]);
        assert_eq!(parts(&talk.last_request()), expected);
        assert_eq!(tools.each_ref().map(Tool::call_count), [1, 0, 1]);
        is_empty(&talk);
        talk.goes("next").await;
        expected.extend(["done", "next"]);
        assert_eq!(parts(&talk.last_request()), expected);
    }
}

/// The person asks something and decides nothing. The next request comes, and later also the first one again.
#[tokio::test]
async fn a_question_in_the_place_of_a_decision_waits_with_the_requests() {
    let tools = [guarded("a", "a"), guarded("b", "b")];
    let mut talk = Talk::new(tools.clone(), ToolApproval::new());
    talk.calls(both());
    let a = approvals(&talk.run("go").await).remove(0);
    let b = approvals(&talk.run("what does it do?").await).remove(0);
    assert_eq!(names(std::slice::from_ref(&b)), ["b"]);
    talk.session = restored(&talk.session);
    let again = approvals(&talk.run(user(vec![yes(&b), text("and then?")])).await);
    assert_eq!(names(&again), ["a"]);
    assert_eq!(talk.client.calls(), 1);
    talk.session = restored(&talk.session);
    talk.says("done");
    talk.goes(yes(&a)).await;
    let results = "function_result";
    let expected = ["go", results, results, "what does it do?", "and then?"];
    assert_eq!(parts(&talk.last_request()), expected);
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
}

/// A rule that the person makes with the first answer allows the second call too. Then no question is left.
#[tokio::test]
async fn a_text_beside_a_standing_approval_goes_on_at_once() {
    let tool = guarded("a", "a");
    let talk = Talk::new(tool.clone(), ToolApproval::new());
    talk.calls([empty_call("1", "a"), empty_call("2", "a")]);
    let request = approvals(&talk.run("go").await).remove(0);
    talk.says("done");
    let always = agent_framework_harness::approval::always_approve_tool(&request, None).unwrap();
    talk.goes(user(vec![always, text("be brief")])).await;
    let expected = ["go", "function_result", "function_result", "be brief"];
    assert_eq!(parts(&talk.last_request()), expected);
    assert_eq!(tool.call_count(), 2);
}

/// The model fails after the approved tools ran. The caller sends its request again, or it writes something else.
#[tokio::test]
async fn a_failed_model_call_neither_loses_nor_repeats_a_text() {
    for (saves_each_call, is_repeated) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let tools = [guarded("a", "a"), guarded("b", "b")];
        let own = tools.clone();
        let talk = Talk::build(|agent| {
            let set = MiddlewareSet::new().with_agent(ToolApproval::new());
            let set = set.with_chat(Fault::at([2]));
            agent
                .tools(own)
                .middleware(set)
                .save_each_call(saves_each_call)
        });
        talk.calls(both());
        let a = approvals(&talk.run("go").await).remove(0);
        let b = approvals(&talk.run(user(vec![yes(&a), text("one")])).await).remove(0);
        let last = user(vec![yes(&b), text("two")]);
        assert!(talk.run(last.clone()).await.end.is_err());
        talk.says("done");
        let next = if is_repeated {
            last
        } else {
            Message::user("three")
        };
        talk.goes(next).await;
        let mut expected = vec!["go", "function_result", "function_result", "one", "two"];
        if !is_repeated {
            expected.push("three");
        }
        assert_eq!(parts(&talk.last_request()), expected, "{saves_each_call}");
        assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
        is_empty(&talk);
    }
}

/// A middleware fails before the agent begins. The decision stays, and the text too, but not when the error refuses the text.
#[tokio::test]
async fn a_text_stays_with_its_decision_until_the_agent_has_it() {
    for (kind, is_kept) in [
        (ErrorKind::Integration, true),
        (ErrorKind::MiddlewareFailure, false),
    ] {
        let tool = guarded("a", "a");
        let own = tool.clone();
        let is_down = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&is_down);
        let gate = from_fn(move |context: &mut AgentContext, next| {
            let is_down = flag.load(Ordering::SeqCst);
            Box::pin(async move {
                if is_down {
                    return Err(Halt::Fail(Error::new(kind, "no")));
                }
                next.run(context).await
            })
        });
        let mut talk = Talk::build(|agent| {
            let set = MiddlewareSet::new().with_agent(ToolApproval::new());
            agent.tools(own).middleware(set.with_agent(gate))
        });
        talk.calls([empty_call("1", "a")]);
        let request = approvals(&talk.run("go").await).remove(0);
        is_down.store(true, Ordering::SeqCst);
        let input = user(vec![yes(&request), text("one")]);
        for _ in 0..2 {
            assert_eq!(talk.run(input.clone()).await.end.unwrap_err().kind(), kind);
            talk.session = restored(&talk.session);
        }
        is_down.store(false, Ordering::SeqCst);
        talk.says("done");
        talk.goes("two").await;
        let sent = talk.last_request();
        assert_eq!(count(&sent, "one"), usize::from(is_kept));
        assert_eq!(parts(&sent).last().unwrap(), "two");
        assert_eq!(tool.call_count(), 1);
    }
}

/// How a person ends a run.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Stop,
    Drop,
}

/// The agent can keep the question of a stopped run itself. Then the approvals must not keep it a second time.
#[tokio::test]
async fn a_stopped_run_has_the_text_once() {
    for end in [End::Stop, End::Drop] {
        for keeps_stopped in [false, true] {
            let started = Arc::new(Notify::new());
            let begins = Arc::clone(&started);
            let run = move |_: agent_framework_core::types::JsonMap, _| {
                begins.notify_one();
                std::future::pending::<Result<String, ToolError>>()
            };
            let slow = Tool::with_schema("a", "", json!({"type": "object"}), run);
            let slow = slow.needs_approval();
            let talk = Talk::build(|agent| {
                let set = MiddlewareSet::new().with_agent(ToolApproval::new());
                let agent = agent.tools([slow, guarded("b", "b")]).middleware(set);
                agent.save_stopped_runs(keeps_stopped)
            });
            talk.calls(both());
            let a = approvals(&talk.run("go").await).remove(0);
            let b = approvals(&talk.run(user(vec![yes(&a), text("one")])).await).remove(0);
            let stop = StopToken::new();
            let input = user(vec![yes(&b), text("two")]);
            let mut stream = talk
                .agent
                .run(input)
                .session(&talk.session)
                .stop(&stop)
                .stream();
            in_time(async {
                tokio::select! {
                    _ = stream.next() => panic!("the tool waits"),
                    () = started.notified() => {}
                }
            })
            .await;
            if end == End::Stop {
                stop.stop("the button");
                assert!(in_time(stream.finish()).await.is_err());
            } else {
                drop(stream);
            }
            talk.says("done").says("later");
            for turn in ["three", "four"] {
                talk.goes(turn).await;
                let sent = talk.last_request();
                let counts = ["one", "two", "three"].map(|text| count(&sent, text));
                assert_eq!(counts, [1, 1, 1], "{end:?} {keeps_stopped}");
            }
        }
    }
}

/// A host that keeps the history sends the whole conversation each time. Then the calls are in the input, the answers belong behind
/// them, and no message comes two times.
#[tokio::test]
async fn answers_to_calls_of_the_input_stand_behind_the_calls() {
    for is_streamed in [false, true] {
        let tools = [guarded("a", "a"), guarded("b", "b")];
        let talk = Talk::new(tools.clone(), ToolApproval::new()).streamed(is_streamed);
        talk.calls(both());
        let a = approvals(&talk.run("go").await).remove(0);
        talk.session.remove("in_memory");
        let mut whole = vec![Message::user("go"), said(&a)];
        whole.push(user(vec![no(&a), text("one")]));
        let b = approvals(&talk.run(whole.clone()).await).remove(0);
        assert_eq!(names(std::slice::from_ref(&b)), ["b"]);
        talk.session.remove("in_memory");
        whole.extend([said(&b), user(vec![yes(&b), text("two")])]);
        talk.says("done");
        talk.goes(whole).await;
        let result = "function_result";
        let expected = ["go", "one", result, result, "two"];
        assert_eq!(parts(&talk.last_request()), expected);
        assert_eq!(tools.map(|tool| tool.call_count()), [0, 1]);
        is_empty(&talk);
    }
}

/// The message of the assistant with this request.
fn said(request: &Content) -> Message {
    Message::new(Role::ASSISTANT, vec![request.clone()])
}
