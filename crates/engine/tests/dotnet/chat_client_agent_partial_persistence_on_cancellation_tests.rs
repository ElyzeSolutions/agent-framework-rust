//! The caller stops a run in the middle of an answer. Nobody asked to save a part of an answer.

use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{Session, StopToken, Tool};
use agent_framework_testkit::{
    FakeClient, Played, Reply, TestAgent, answer, broken_pair, describe, in_time, results,
    saved_history, tool, update,
};

use super::approve;

/// The run stops when the last prepared answer has sent its part.
async fn run_until_stopped(agent: TestAgent, session: &Session, calls: usize) -> Played {
    stop_with(agent, session, Message::user("Hello"), calls).await
}

/// The same with this input.
async fn stop_with(
    mut agent: TestAgent,
    session: &Session,
    input: Message,
    calls: usize,
) -> Played {
    let stop = StopToken::new();
    agent.stop = stop.clone();
    let client = agent.client.clone();
    let stopper = in_time(async {
        while client.calls() < calls {
            tokio::task::yield_now().await;
        }
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        stop.stop("the caller cancels");
    });
    let run = Box::pin(agent.run(session, [input], true));
    let (played, ()) = tokio::join!(run, stopper);
    let error = played.end.as_ref().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    played
}

#[tokio::test]
async fn run_streaming_async_flag_disabled_does_not_persist_on_cancellation_async() {
    let part = update(vec![Content::text("partial")]);
    let client = FakeClient::new([Reply::Silent(vec![part])]);
    let session = Session::new();
    let played = run_until_stopped(TestAgent::with_history(&client, &[]), &session, 1).await;
    let texts: String = played.contents().filter_map(Content::as_text).collect();
    assert_eq!(texts, "partial");
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn run_streaming_async_flag_disabled_per_service_call_persistence_does_not_persist_cancelled_call_async()
 {
    let weather = tool("GetWeather", &[], |_| "Sunny".to_owned());
    let call = Content::function_call("call1", "GetWeather", "{}");
    let client = FakeClient::new([
        Reply::from(answer(vec![call])),
        Reply::Silent(vec![update(vec![Content::text("It is sun")])]),
    ]);
    let agent = TestAgent::with_history(&client, &[weather]).each_call();
    let session = Session::new();
    run_until_stopped(agent, &session, 2).await;
    let expected = ["user:text:Hello", "assistant:function_call:call1"];
    assert_eq!(describe(&saved_history(&session)), expected);
}

/// The caller cancels in the last prepared answer. The next turn starts no tool again, and each call has one result.
async fn approve_and_stop(answers: Vec<Reply>, tools: &[Tool], call_ids: &[&str]) {
    let last = answers.len();
    let client = FakeClient::new(answers);
    let agent = TestAgent::with_history(&client, tools).each_call();
    let session = Session::new();
    let paused = agent.run(&session, ["What's the weather?"], true).await;
    let approval = approve(&paused);
    assert_eq!(approval.contents.len(), 1);
    stop_with(agent.clone(), &session, approval, last).await;
    let thanks = agent.run(&session, ["Thanks"], true).await;
    thanks.end.unwrap();
    for tool in tools {
        assert_eq!(tool.call_count(), 1, "{}", tool.name());
    }
    let history = saved_history(&session);
    let request = client.requests().pop().unwrap();
    let request: Vec<Message> = request.messages.visible().cloned().collect();
    for messages in [&history, &request] {
        let ids = results(messages).into_iter().map(|(call_id, _)| call_id);
        assert_eq!(ids.collect::<Vec<_>>(), call_ids);
        // Each result stands behind its call, and nothing stands between them.
        assert_eq!(broken_pair(messages), None);
    }
}

fn calls(parts: &[(&str, &str)]) -> Reply {
    let parts = parts.iter();
    let parts = parts.map(|(call_id, name)| Content::function_call(*call_id, *name, "{}"));
    Reply::from(answer(parts.collect()))
}

fn part_of_text(text: &str) -> Reply {
    Reply::Silent(vec![update(vec![Content::text(text)])])
}

fn weather() -> Tool {
    tool("GetWeather", &[], |_| "Sunny".to_owned())
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_per_service_call_persistence_approved_tool_then_cancellation_next_turn_does_not_settle_call_again_async()
 {
    let answers = vec![calls(&[("call1", "GetWeather")]), part_of_text("It is sun")];
    Box::pin(approve_and_stop(
        answers,
        &[weather().needs_approval()],
        &["call1"],
    ))
    .await;
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_per_service_call_persistence_approved_tool_then_cancellation_in_later_service_call_next_turn_does_not_settle_call_again_async()
 {
    let time = tool("GetTime", &[], |_| "12:00".to_owned());
    let answers = vec![
        calls(&[("call1", "GetWeather")]),
        calls(&[("call2", "GetTime")]),
        part_of_text("It is sun"),
    ];
    let tools = [weather().needs_approval(), time];
    Box::pin(approve_and_stop(answers, &tools, &["call1", "call2"])).await;
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_per_service_call_persistence_auto_approved_tool_then_cancellation_next_turn_does_not_execute_again_async()
 {
    let book = tool("BookTrip", &[], |_| "Booked".to_owned()).needs_approval();
    let answers = vec![
        calls(&[("call1", "BookTrip"), ("call2", "GetWeather")]),
        part_of_text("Your trip is bo"),
    ];
    Box::pin(approve_and_stop(
        answers,
        &[book, weather()],
        &["call1", "call2"],
    ))
    .await;
}
