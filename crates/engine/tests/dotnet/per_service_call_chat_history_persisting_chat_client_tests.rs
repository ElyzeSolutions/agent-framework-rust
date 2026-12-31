//! An agent that saves its history after each model call.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponse, Content, ContinuationToken, Message, Result, UsageDetails,
};
use agent_framework_core::{BoxFuture, ClientInfo, History, HistoryStore, Session};
use agent_framework_engine::LOCAL_HISTORY_CONVERSATION;
use agent_framework_testkit::{
    FakeClient, Logs, Reply, TestAgent, answer, describe, in_time, saved_history, say, tool, update,
};
use futures_util::StreamExt as _;
use serde_json::json;

/// No input: the run only goes on with a token.
const NOTHING: [Message; 0] = [];

/// Notes each save, and never removes a message that it has already.
#[derive(Clone, Default)]
struct Saves(Arc<Mutex<Vec<Vec<Message>>>>);

impl HistoryStore for Saves {
    fn id(&self) -> &'static str {
        "TestChatHistoryProvider"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let messages = self.0.lock().unwrap().concat();
        Box::pin(std::future::ready(Ok(messages)))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(messages.to_vec());
        Box::pin(std::future::ready(Ok(())))
    }
}

/// The saves of a run with one tool call.
async fn saves_of_a_loop() -> Vec<Vec<String>> {
    let call = Content::function_call("call1", "myTool", "{}");
    let client = FakeClient::new([answer(vec![call]), say("final response")]);
    let saves = Saves::default();
    let agent = TestAgent::new(
        &client,
        &[tool("myTool", &[], |_| "tool result".to_owned())],
    )
    .provider(History::new(saves.clone()))
    .each_call();
    agent
        .run(&Session::new(), ["test"], false)
        .await
        .end
        .unwrap();
    assert_eq!(client.calls(), 2);
    let saves = saves.0.lock().unwrap().clone();
    saves.iter().map(describe).collect()
}

#[tokio::test]
async fn run_async_persists_per_service_call_during_function_invocation_loop_async() {
    let saves = saves_of_a_loop().await;
    assert_eq!(saves.len(), 2);
    assert_eq!(
        saves[0],
        ["user:text:test", "assistant:function_call:call1"]
    );
    assert!(!saves[1].contains(&"user:text:test".to_owned()));
    assert_eq!(saves[1].last().unwrap(), "assistant:text:final response");
}

#[tokio::test]
async fn run_async_does_not_re_notify_response_messages_as_request_messages_during_fic_loop_async()
{
    let saves = saves_of_a_loop().await;
    let expected = [
        "tool:function_result:call1",
        "assistant:text:final response",
    ];
    assert_eq!(saves[1], expected);
}

/// In .NET a program builds the chain of its client and can forget the part that saves. Here only the history can be missing.
#[tokio::test]
async fn agent_construction_reports_missing_persistence_middleware_only_when_absent() {
    for has_history in [true, false] {
        let logs = Logs::start();
        let client = FakeClient::new([say("response")]);
        let agent = if has_history {
            TestAgent::with_history(&client, &[])
        } else {
            TestAgent::new(&client, &[])
        };
        let agent = agent.each_call();
        agent
            .run(&Session::new(), ["test"], false)
            .await
            .end
            .unwrap();
        let warnings = logs.warnings().into_iter();
        let warnings = warnings.filter(|one| one.contains("Chat history will not be persisted"));
        assert_eq!(warnings.count(), usize::from(!has_history));
    }
}

async fn assert_usage(reply: Reply, is_streamed: bool) {
    let client = FakeClient::new([reply]);
    let agent = TestAgent::with_history(&client, &[]).each_call();
    let played = agent.run(&Session::new(), ["test"], is_streamed).await;
    assert_eq!(played.response().usage_details, Some(usage()));
}

fn usage() -> UsageDetails {
    let counts = json!({"input_token_count": 21, "output_token_count": 9, "total_token_count": 30});
    serde_json::from_value(counts).unwrap()
}

#[tokio::test]
async fn run_async_passes_usage_through_unchanged_async() {
    let mut response = say("response");
    response.usage_details = Some(usage());
    assert_usage(response.into(), false).await;
}

#[tokio::test]
async fn run_streaming_async_passes_usage_through_unchanged_async() {
    let updates = vec![
        update(vec![Content::text("response")]),
        update(vec![Content::usage(usage())]),
    ];
    assert_usage(updates.into(), true).await;
}

/// The conversation id of each request of a run with a tool call. Only the second request can have the mark.
async fn ids_of_requests(is_streamed: bool, conversation: Option<&str>) -> Vec<Option<String>> {
    let on = |mut response: ChatResponse| {
        response.conversation_id = conversation.map(str::to_owned);
        response
    };
    let call = Content::function_call("call1", "myTool", "{}");
    let client = FakeClient::new([on(answer(vec![call])), on(say("response"))]);
    let client = client.with_info(ClientInfo {
        stores_by_default: conversation.is_some(),
        ..ClientInfo::default()
    });
    let mut agent =
        TestAgent::with_history(&client, &[tool("myTool", &[], |_| "result".to_owned())])
            .each_call();
    agent.options.instructions = Some("test".into());
    let session = Session::new();
    session.set_service_id(conversation.map(Into::into));
    let played = agent.run(&session, ["test"], is_streamed).await;
    let id = played.response().conversation_id.clone();
    assert_ne!(id.as_deref(), Some(LOCAL_HISTORY_CONVERSATION));
    let requests = client.requests().into_iter();
    requests
        .map(|request| request.options.conversation_id)
        .collect()
}

#[tokio::test]
async fn run_async_sets_and_strips_sentinel_conversation_id_when_per_service_call_persistence_active_async()
 {
    assert_eq!(ids_of_requests(false, None).await, [None, None]);
}

#[tokio::test]
async fn run_streaming_async_sets_and_strips_sentinel_conversation_id_when_per_service_call_persistence_active_async()
 {
    assert_eq!(ids_of_requests(true, None).await, [None, None]);
}

#[tokio::test]
async fn run_async_does_not_set_sentinel_when_real_conversation_id_exists_async() {
    let id = Some("real-conv-123".to_owned());
    let ids = ids_of_requests(false, id.as_deref()).await;
    assert_eq!(ids, [id.clone(), id]);
}

fn token() -> ContinuationToken {
    serde_json::from_value(json!({"response_id": "resp_1"})).unwrap()
}

/// An agent that works in the background.
fn background(client: &FakeClient, saves_each_call: bool) -> TestAgent {
    let mut agent = TestAgent::with_history(client, &[]);
    agent.saves_each_call = saves_each_call;
    agent
        .options
        .extra
        .insert("background".to_owned(), json!(true));
    agent
}

async fn assert_saves_a_background_run_once(is_streamed: bool) {
    for saves_each_call in [true, false] {
        let client = FakeClient::new([say("done")]);
        let session = Session::new();
        let agent = background(&client, saves_each_call);
        agent
            .run(&session, ["Hello"], is_streamed)
            .await
            .end
            .unwrap();
        let expected = ["user:text:Hello", "assistant:text:done"];
        assert_eq!(describe(&saved_history(&session)), expected);
    }
}

#[tokio::test]
async fn run_async_does_not_duplicate_messages_when_allow_background_responses_async() {
    assert_saves_a_background_run_once(false).await;
}

#[tokio::test]
async fn run_streaming_async_does_not_duplicate_messages_when_allow_background_responses_async() {
    assert_saves_a_background_run_once(true).await;
}

#[tokio::test]
async fn run_async_does_not_duplicate_messages_when_resumed_with_continuation_token_async() {
    let mut histories = Vec::new();
    for saves_each_call in [true, false] {
        let mut started = say("");
        started.messages.clear();
        started.continuation_token = Some(token());
        let client = FakeClient::new([started, say("done")]);
        let session = Session::new();
        let mut agent = background(&client, saves_each_call);
        let first = agent.run(&session, ["Hello"], false).await;
        agent.options.continuation_token = first.response().continuation_token.clone();
        assert_eq!(agent.options.continuation_token, Some(token()));
        agent.run(&session, NOTHING, false).await.end.unwrap();
        histories.push(describe(&saved_history(&session)));
    }
    assert_eq!(histories[0], ["user:text:Hello", "assistant:text:done"]);
    assert_eq!(histories[0], histories[1]);
}

/// Reads one update of a run that saves at its end, and leaves.
async fn read_one(
    agent: &TestAgent,
    session: &Session,
    input: Vec<Message>,
) -> Option<ContinuationToken> {
    let mut stream = agent.open(session, input).await.unwrap();
    let update = in_time(stream.next()).await.unwrap().unwrap();
    update.continuation_token
}

fn part(text: &str, token: Option<ContinuationToken>) -> Reply {
    let mut update = update(vec![Content::text(text)]);
    update.continuation_token = token;
    vec![update].into()
}

#[tokio::test]
async fn run_streaming_async_does_not_persist_input_messages_when_continuation_token_was_emitted_async()
 {
    let client = FakeClient::new([part("partial", Some(token()))]);
    let session = Session::new();
    let agent = background(&client, true);
    let seen = read_one(&agent, &session, vec![Message::user("Hello")]).await;
    assert_eq!(seen, Some(token()));
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn run_streaming_async_does_not_duplicate_messages_when_resumed_run_is_abandoned_before_new_token_async()
 {
    let client = FakeClient::new([part("partial", Some(token())), part(" rest", None)]);
    let session = Session::new();
    let mut agent = background(&client, true);
    agent.options.continuation_token =
        read_one(&agent, &session, vec![Message::user("Hello")]).await;
    assert!(agent.options.continuation_token.is_some());
    assert_eq!(read_one(&agent, &session, Vec::new()).await, None);
    assert_eq!(client.calls(), 2);
    assert_eq!(saved_history(&session), []);
}
