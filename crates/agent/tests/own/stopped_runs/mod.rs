//! A person stops a run or its reader goes away, and the agent keeps the question and the half answer. After each of them the next
//! question works.

mod each_event;
mod limits;
mod middleware;
mod saving;

use std::future::pending;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder, STOPPED_ANSWER, SessionHistory};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ErrorKind, FunctionCall, JsonMap, Message, Result,
    Role,
};
use agent_framework_core::{AgentExt, AgentStream, History, Session, StopToken, Tool, ToolError};
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, contents, describe, in_time, reloaded, saved_history,
    say, tool, update,
};
use futures_util::StreamExt;
use serde_json::json;

use crate::support::Log;

/// How the run ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    /// The program stops the run and reads its error.
    Stop,
    /// The reader drops the stream.
    Drop,
}

/// Each way to end, with a history that is saved at the end of a run and after each model call.
const WAYS: [(End, bool); 4] = [
    (End::Stop, false),
    (End::Stop, true),
    (End::Drop, false),
    (End::Drop, true),
];

fn half(text: &str) -> Vec<Content> {
    vec![Content::text(text)]
}

/// An answer that says something and is silent then.
fn cut(contents: Vec<Content>) -> Reply {
    Reply::Silent(vec![update(contents)])
}

fn call(id: &str, name: &str) -> Content {
    FunctionCall::new(id, name, "{}").into()
}

/// A tool that never ends, and one that ends at once.
fn tools(log: &Log) -> [Tool; 2] {
    let (slow, quick) = (log.clone(), log.clone());
    let schema = json!({"type": "object"});
    let slow = Tool::with_schema("slow", "", schema, move |_: JsonMap, _| {
        slow.add("slow".to_owned());
        pending::<Result<Vec<Content>, ToolError>>()
    });
    let quick = tool("quick", &[], move |_| {
        quick.add("quick".to_owned());
        "done".to_owned()
    });
    [slow, quick]
}

fn builder(client: &FakeClient) -> ChatAgentBuilder {
    let builder = ChatAgent::builder(client.clone()).name("guide");
    let builder = builder.provider(History::new(SessionHistory::new()));
    builder.save_stopped_runs(true)
}

/// Reads until the reader has seen this, and ends the run.
async fn read_and_end(
    mut stream: AgentStream,
    end: End,
    stop: &StopToken,
    is_seen: impl Fn(&AgentResponseUpdate) -> bool,
) {
    while !is_seen(&in_time(stream.next()).await.unwrap().unwrap()) {}
    end_now(stream, end, stop).await;
}

async fn end_now(stream: AgentStream, end: End, stop: &StopToken) {
    if end == End::Stop {
        stop.stop("the button");
        let error = in_time(stream.finish()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
    }
}

/// Lets the stream work until nothing more happens.
async fn read_until(stream: &mut AgentStream, mut is_there: impl FnMut() -> bool) {
    in_time(async {
        while !is_there() {
            let next = std::pin::pin!(stream.next());
            tokio::select! {
                biased;
                _ = next => {}
                () = tokio::task::yield_now() => {}
            }
        }
    })
    .await;
}

/// The next question, after the program saved the session and loaded it again. Gives what the model got.
async fn ask_next(agent: &ChatAgent, client: &FakeClient, session: &Session) -> Vec<String> {
    let session = reloaded(session);
    let answer: AgentResponse = in_time(agent.run("next").session(&session)).await.unwrap();
    assert_eq!(answer.messages.len(), 1);
    let got = describe(client.requests().last().unwrap().messages.visible());
    // The history has the same, one time.
    let mut expected = got.clone();
    expected.push(format!("assistant:text:{}", answer.text()));
    let mut history = describe(&saved_history(&session));
    // The history also has the decisions of a person, as after each other run.
    history.retain(|content| !content.contains(":function_approval_"));
    assert_eq!(history, expected);
    // Nothing else waits.
    assert_eq!(client.open_requests(), 0);
    let again = in_time(agent.run("more").session(&session)).await;
    again.unwrap();
    expected.push("user:text:more".to_owned());
    let got = describe(client.requests().last().unwrap().messages.visible());
    assert_eq!(got, expected);
    // A service refuses a call without its result.
    for request in client.requests() {
        assert_eq!(broken_pair(request.messages.visible()), None);
    }
    got[..got.len() - 2].to_vec()
}

fn marked(messages: &[Message]) -> Vec<bool> {
    let mark = |message: &Message| message.additional_properties.contains_key(STOPPED_ANSWER);
    messages.iter().map(mark).collect()
}

fn result_text(session: &Session, call_id: &str) -> String {
    let history = saved_history(session);
    let contents = contents(&history).into_iter();
    let mut results = contents.filter_map(Content::as_function_result);
    let result = results.find(|result| result.call_id == call_id);
    result.unwrap().text().to_owned()
}

#[tokio::test]
async fn a_half_text_stays() {
    for (end, saves_each_call) in WAYS {
        let client = FakeClient::new([cut(half("Once upon")), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a story").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        if end == End::Stop {
            // The program can show it at once.
            let saved = saved_history(&session);
            let expected = ["user:text:a story", "assistant:text:Once upon"];
            assert_eq!(describe(&saved), expected);
            assert_eq!(marked(&saved), [false, true]);
            assert_eq!(saved[1].author_name.as_deref(), Some("guide"));
        }
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:a story",
            "assistant:text:Once upon",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
    }
}

#[tokio::test]
async fn a_question_without_any_answer_stays() {
    for (end, saves_each_call) in WAYS {
        let client = FakeClient::new([Reply::Silent(Vec::new()), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a story").session(&session).stop(&stop);
        let mut stream = run.stream();
        read_until(&mut stream, || client.open_requests() == 1).await;
        end_now(stream, end, &stop).await;
        let got = ask_next(&agent, &client, &session).await;
        assert_eq!(got, ["user:text:a story", "user:text:next"], "{end:?}");
    }
}

#[tokio::test]
async fn a_call_that_did_not_start_gets_a_result() {
    for (end, saves_each_call) in WAYS {
        let log = Log::default();
        let whole = answer(vec!["I look.".into(), call("c1", "quick")]);
        let client = FakeClient::new([whole, say("good")]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.tools(tools(&log)).build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("look").session(&session).stop(&stop);
        let has_call = |update: &AgentResponseUpdate| {
            let mut contents = update.contents.iter();
            contents.any(|content| content.as_function_call().is_some())
        };
        read_and_end(run.stream(), end, &stop, has_call).await;
        assert_eq!(log.take(), [""; 0], "the tool did not run");
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:look",
            "assistant:text:I look.",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
        assert_eq!(log.take(), [""; 0]);
    }
}

#[tokio::test]
async fn a_call_that_works_gets_a_result_that_says_so() {
    for (end, saves_each_call) in WAYS {
        let log = Log::default();
        let calls = vec![call("c1", "quick"), call("c2", "slow")];
        let client = FakeClient::new([answer(calls), say("good")]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.tools(tools(&log)).build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("work").session(&session).stop(&stop);
        let mut stream = run.stream();
        let mut started = Vec::new();
        read_until(&mut stream, || {
            started.extend(log.take());
            started.len() == 2
        })
        .await;
        end_now(stream, end, &stop).await;
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:work",
            "assistant:function_call:c1",
            "assistant:function_call:c2",
            "tool:function_result:c1",
            "tool:function_result:c2",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
        assert_eq!(log.take(), [""; 0], "no tool runs again");
        if end == End::Stop {
            assert_eq!(result_text(&session, "c1"), "done");
            let text = result_text(&session, "c2");
            assert!(text.contains("not known whether"), "{text}");
        }
    }
}

#[tokio::test]
async fn a_half_text_after_a_tool_stays_behind_its_result() {
    for (end, saves_each_call) in WAYS {
        let log = Log::default();
        let first = answer(vec![call("c1", "quick")]);
        let client = FakeClient::new([first.into(), cut(half("It is")), say("good").into()]);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.tools(tools(&log)).build().unwrap();
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("work").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:work",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "assistant:text:It is",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
        assert_eq!(log.take(), ["quick"]);
    }
}

#[tokio::test]
async fn several_stopped_runs_stay_in_their_order() {
    for (end, saves_each_call) in WAYS {
        let replies = [cut(half("one")), cut(half("two")), say("good").into()];
        let client = FakeClient::new(replies);
        let agent = builder(&client).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let session = Session::new();
        for _ in 0..2 {
            // The person asks the same again, because the first answer stopped.
            let stop = StopToken::new();
            let run = agent.run("again").session(&session).stop(&stop);
            read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        }
        let got = ask_next(&agent, &client, &session).await;
        let expected = [
            "user:text:again",
            "assistant:text:one",
            "user:text:again",
            "assistant:text:two",
            "user:text:next",
        ];
        assert_eq!(got, expected, "{end:?} {saves_each_call}");
    }
}

/// Without a stream, a program can stop the run too.
#[tokio::test]
async fn a_run_without_a_stream_keeps_its_question() {
    let client = FakeClient::new([Reply::Silent(Vec::new()), say("good").into()]);
    let agent = builder(&client).build().unwrap();
    let (session, stop) = (Session::new(), StopToken::new());
    let run = agent.run("a story").session(&session).stop(&stop);
    let stopper = async {
        while client.open_requests() == 0 {
            tokio::task::yield_now().await;
        }
        stop.stop("the button");
    };
    let (end, ()) = in_time(async { tokio::join!(run, stopper) }).await;
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    let got = ask_next(&agent, &client, &session).await;
    assert_eq!(got, ["user:text:a story", "user:text:next"]);
}

/// A person said yes, and then stopped the run. The yes is used up, and the tool does not run a second time.
#[tokio::test]
async fn an_approved_call_keeps_its_result() {
    for (end, saves_each_call) in WAYS {
        for is_running in [false, true] {
            let log = Log::default();
            let name = if is_running { "slow" } else { "quick" };
            let first = answer(vec![call("c1", name)]);
            let mut replies: Vec<Reply> = vec![first.into()];
            if !is_running {
                replies.push(cut(half("It is")));
            }
            replies.push(say("good").into());
            let client = FakeClient::new(replies);
            let tools = tools(&log).map(Tool::needs_approval);
            let agent = builder(&client).save_each_call(saves_each_call);
            let agent = agent.tools(tools).build().unwrap();
            let (session, stop) = (Session::new(), StopToken::new());
            let asked = in_time(agent.run("work").session(&session)).await.unwrap();
            let yes = asked.user_input_requests().next().unwrap();
            let yes = yes.to_approval_response(true).unwrap();
            let yes = Message::new(Role::USER, vec![yes]);
            let mut stream = agent.run(yes).session(&session).stop(&stop).stream();
            if is_running {
                read_until(&mut stream, || !log.is_empty()).await;
                end_now(stream, end, &stop).await;
            } else {
                read_and_end(stream, end, &stop, |update| !update.text().is_empty()).await;
            }
            let got = ask_next(&agent, &client, &session).await;
            let mut expected = vec![
                "user:text:work",
                "assistant:function_call:c1",
                "tool:function_result:c1",
            ];
            if !is_running {
                expected.push("assistant:text:It is");
            }
            expected.push("user:text:next");
            assert_eq!(got, expected, "{end:?} {saves_each_call} {is_running}");
            assert_eq!(log.take(), [name]);
        }
    }
}
