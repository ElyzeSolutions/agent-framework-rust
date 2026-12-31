//! The caller stops a run in the middle of an answer. Nobody asked to save a part of an answer.

use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_core::{Session, StopToken};
use agent_framework_testkit::{
    FakeClient, Played, Reply, TestAgent, answer, describe, in_time, saved_history, tool, update,
};

/// The run stops when the last prepared answer has sent its part.
async fn run_until_stopped(mut agent: TestAgent, session: &Session, calls: usize) -> Played {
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
    let (played, ()) = tokio::join!(agent.run(session, ["Hello"], true), stopper);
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
