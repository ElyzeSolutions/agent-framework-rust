//! The caller stops a run in the middle of an answer, and the agent keeps the question and that part.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{
    ChatAgent, ChatAgentBuilder, STOPPED_ANSWER, SaveStoppedRuns, SessionHistory,
};
use agent_framework_core::types::{
    AgentResponseUpdate, ChatResponseUpdate, Content, ErrorKind, JsonMap, Message, Result,
};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatOptions, History, HistoryStore, Run, Session, StopToken, Tool,
};
use agent_framework_testkit::{
    FakeClient, Reply, answer, describe, in_time, saved_history, tool, update,
};
use futures_util::StreamExt;

fn text(text: &str) -> ChatResponseUpdate {
    update(vec![Content::text(text)])
}

fn call(name: &str) -> Reply {
    answer(vec![Content::function_call("call1", name, "{}")]).into()
}

fn agent(client: &FakeClient) -> ChatAgentBuilder {
    let history = History::new(SessionHistory::new());
    ChatAgent::builder(client.clone()).provider(history)
}

fn weather() -> Tool {
    tool("GetWeather", &[], |_| "Sunny".to_owned())
}

/// Reads until an answer has nothing more. Then the caller stops the run.
async fn consume_until_cancelled(
    run: Run<'_, ChatAgent>,
    client: &FakeClient,
) -> Vec<AgentResponseUpdate> {
    let stop = StopToken::new();
    let mut stream = run.stop(&stop).stream();
    let mut received = Vec::new();
    let error = in_time(async {
        loop {
            let mut waited = 0;
            let next = loop {
                let next = std::pin::pin!(stream.next());
                tokio::select! {
                    biased;
                    next = next => break next,
                    () = tokio::task::yield_now() => {}
                }
                waited += 1;
                if waited == 20 && client.open_requests() == 1 {
                    stop.stop("the caller cancels");
                }
            };
            match next.unwrap() {
                Ok(update) => received.push(update),
                Err(error) => return error,
            }
        }
    });
    assert_eq!(error.await.kind(), ErrorKind::Cancelled);
    received
}

fn texts(updates: &[AgentResponseUpdate]) -> String {
    updates.iter().map(AgentResponseUpdate::text).collect()
}

fn is_marked(message: &Message) -> bool {
    message.additional_properties.get(STOPPED_ANSWER) == Some(&true.into())
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_persists_request_and_partial_response_async() {
    let client = FakeClient::new([Reply::Silent(vec![text("par"), text("tial")])]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    let received = consume_until_cancelled(agent.run("Hello").session(&session), &client).await;
    assert_eq!(texts(&received), "partial");
    let history = saved_history(&session);
    let expected = ["user:text:Hello", "assistant:text:partial"];
    assert_eq!(describe(&history), expected);
    assert!(!is_marked(&history[0]));
    assert!(is_marked(&history[1]));
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_cancelled_before_first_update_persists_only_request_async()
 {
    let client = FakeClient::new([Reply::Silent(Vec::new())]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    let received = consume_until_cancelled(agent.run("Hello").session(&session), &client).await;
    assert_eq!(received, []);
    assert_eq!(describe(&saved_history(&session)), ["user:text:Hello"]);
}

#[tokio::test]
async fn run_streaming_async_run_options_false_overrides_agent_level_true_async() {
    let client = FakeClient::new([Reply::Silent(vec![text("partial")])]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    let run = agent.run("Hello").session(&session);
    consume_until_cancelled(run.value(SaveStoppedRuns(false)), &client).await;
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn run_streaming_async_run_options_true_overrides_agent_level_false_async() {
    let client = FakeClient::new([Reply::Silent(vec![text("partial")])]);
    let agent = agent(&client).build().unwrap();
    let session = Session::new();
    let run = agent.run("Hello").session(&session);
    consume_until_cancelled(run.value(SaveStoppedRuns(true)), &client).await;
    let history = saved_history(&session);
    let expected = ["user:text:Hello", "assistant:text:partial"];
    assert_eq!(describe(&history), expected);
    assert!(is_marked(&history[1]));
}

async fn check_tool_loop(saves_each_call: bool) {
    let replies = [call("GetWeather"), Reply::Silent(vec![text("It is sun")])];
    let client = FakeClient::new(replies);
    let agent = agent(&client).tools(weather()).save_stopped_runs(true);
    let agent = agent.save_each_call(saves_each_call).build().unwrap();
    let session = Session::new();
    consume_until_cancelled(agent.run("Hello").session(&session), &client).await;
    let history = saved_history(&session);
    let expected = [
        "user:text:Hello",
        "assistant:function_call:call1",
        "tool:function_result:call1",
        "assistant:text:It is sun",
    ];
    assert_eq!(describe(&history), expected);
    assert!(is_marked(&history[3]));
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_keeps_matched_function_call_and_result_async() {
    check_tool_loop(false).await;
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_per_service_call_persistence_persists_each_message_once_async()
 {
    check_tool_loop(true).await;
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_non_caller_cancellation_does_not_persist_async() {
    let error = agent_framework_core::types::Error::new(ErrorKind::Cancelled, "independent");
    let client = FakeClient::new([Reply::Broken(vec![text("partial")], error)]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    let stream = agent.run("Hello").session(&session).stream();
    in_time(stream.finish()).await.unwrap_err();
    assert_eq!(saved_history(&session), []);
}

/// A store that never works.
struct Broken(Arc<AtomicUsize>);

impl HistoryStore for Broken {
    fn id(&self) -> &'static str {
        "broken"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn save<'a>(&'a self, _: &'a Session, new: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        assert_eq!(new.len(), 2);
        self.0.fetch_add(1, Ordering::SeqCst);
        let error = agent_framework_core::types::Error::new(ErrorKind::Storage, "Storage failure");
        Box::pin(async { Err(error) })
    }
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_persistence_failure_rethrows_original_cancellation_async()
{
    let client = FakeClient::new([Reply::Silent(vec![text("partial")])]);
    let saves = Arc::new(AtomicUsize::new(0));
    let history = History::new(Broken(Arc::clone(&saves)));
    let agent = ChatAgent::builder(client.clone()).provider(history);
    let agent = agent.save_stopped_runs(true).build().unwrap();
    // `consume_until_cancelled` checks the error.
    let session = Session::new();
    consume_until_cancelled(agent.run("Hello").session(&session), &client).await;
    assert_eq!(saves.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_background_responses_does_not_persist_async() {
    let client = FakeClient::new([Reply::Silent(vec![text("partial")])]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    let options = ChatOptions {
        extra: JsonMap::from_iter([("background".to_owned(), true.into())]),
        ..ChatOptions::default()
    };
    let run = agent.run("Hello").session(&session).options(options);
    consume_until_cancelled(run, &client).await;
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_service_managed_history_does_not_persist_async() {
    let mut part = text("partial");
    part.conversation_id = Some("conv-1".to_owned());
    let client = FakeClient::new([Reply::Silent(vec![part])]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    consume_until_cancelled(agent.run("Hello").session(&session), &client).await;
    assert_eq!(session.service_id(), None);
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn run_streaming_async_flag_enabled_next_run_includes_persisted_partial_interaction_async() {
    let complete = Reply::from(answer(vec!["complete".into()]));
    let client = FakeClient::new([Reply::Silent(vec![text("partial")]), complete]);
    let agent = agent(&client).save_stopped_runs(true).build().unwrap();
    let session = Session::new();
    consume_until_cancelled(agent.run("Hello").session(&session), &client).await;
    let run = agent.run("Continue").session(&session).stream();
    in_time(run.finish()).await.unwrap();
    let expected = [
        "user:text:Hello",
        "assistant:text:partial",
        "user:text:Continue",
    ];
    assert_eq!(describe(client.requests()[1].messages.visible()), expected);
    assert_eq!(saved_history(&session).len(), 4);
}
