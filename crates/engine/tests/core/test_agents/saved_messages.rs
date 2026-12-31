//! What goes to the model, and what a history gets.

use std::sync::{Arc, Mutex};

use agent_framework_core::transcript::{Entry, MessageList, Origin};
use agent_framework_core::types::{
    ChatResponse, ContinuationToken, FinishReason, Message, Raw, Result,
};
use agent_framework_core::{
    BoxFuture, ChatContext, CompactionStrategy, History, MiddlewareSet, Session, Turn, from_fn,
};
use agent_framework_engine::{CallHistory, HistoryOwner, NamedMessages, SaveEachCall, SavedCall};
use agent_framework_testkit::{FakeClient, Play, Played, TestAgent, options, say};
use serde_json::json;

use super::{ANSWER, Prepare, QUESTION, Spy, lookup_weather, weather};

/// Remembers what each call gives to a history.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<SavedCall>>>);

impl CallHistory for Calls {
    fn read_ids(&self) -> Vec<Arc<str>> {
        Vec::new()
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<NamedMessages>>> {
        let calls = self.0.lock().unwrap();
        let mut messages = Vec::new();
        for call in calls.iter() {
            messages.extend(call.input.iter().chain(&call.response.messages).cloned());
        }
        Box::pin(std::future::ready(Ok(vec![("calls".into(), messages)])))
    }

    fn save<'a>(&'a self, _: &'a Session, call: &'a SavedCall) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(call.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Runs with these answers, and gives what the history got.
async fn saved_calls(answers: [ChatResponse; 2], is_streamed: bool) -> (Played, Vec<SavedCall>) {
    let calls = Calls::default();
    let session = Session::new();
    let layer = SaveEachCall::new(Arc::new(calls.clone()), session.clone(), false);
    let client = FakeClient::new(answers);
    let play = Play::new(&client, options(&[lookup_weather()]))
        .session(&session)
        .messages(vec![Message::user(QUESTION)])
        .middleware(MiddlewareSet::new().with_chat(layer))
        .request(|request| request.history = HistoryOwner::Program);
    let played = play.run(is_streamed).await;
    let calls = calls.0.lock().unwrap().clone();
    (played, calls)
}

#[tokio::test]
async fn test_per_service_call_history_provider_receives_full_agent_response_metadata() {
    let [mut first, mut last] = weather();
    first.response_id = Some("resp_call_1".to_owned());
    first.created_at = Some("2026-07-07T12:02:00Z".to_owned());
    first.finish_reason = Some(FinishReason::TOOL_CALLS);
    let usage = json!({"input_token_count": 5, "output_token_count": 1, "total_token_count": 6});
    first.usage_details = Some(serde_json::from_value(usage).unwrap());
    let token = json!({"token": "psc-next"}).as_object().cloned();
    first.continuation_token = token.map(ContinuationToken);
    let provider = ("provider".to_owned(), json!("psc-test"));
    first.additional_properties.extend([provider]);
    first.raw = Raw::new("the object of the provider");
    last.response_id = Some("resp_call_2".to_owned());

    let (played, calls) = saved_calls([first.clone(), last], false).await;
    assert_eq!(played.response().text(), ANSWER);
    assert_eq!(calls.len(), 2);
    let saved = &calls[0].response;
    assert_eq!(saved.response_id, None);
    assert_eq!(saved.created_at, first.created_at);
    assert_eq!(saved.finish_reason, first.finish_reason);
    assert_eq!(saved.usage_details, first.usage_details);
    assert_eq!(saved.continuation_token, first.continuation_token);
    assert_eq!(saved.additional_properties, first.additional_properties);
    assert_eq!(saved.raw.get::<&str>(), Some(&"the object of the provider"));
}

#[tokio::test]
async fn test_streaming_per_service_call_persistence_hides_response_id_from_after_run() {
    let [mut first, mut last] = weather();
    first.response_id = Some("resp_call_1".to_owned());
    last.response_id = Some("resp_call_2".to_owned());
    let (played, calls) = saved_calls([first, last], true).await;
    assert_eq!(played.response().response_id, None);
    let ids: Vec<_> = calls
        .iter()
        .map(|call| &call.response.response_id)
        .collect();
    assert_eq!(ids, [&None, &None]);
}

#[tokio::test]
async fn test_chat_agent_without_per_service_call_persistence_preserves_response_id() {
    let mut hello = say("Hello");
    hello.response_id = Some("resp_call_1".to_owned());
    let client = FakeClient::new([hello]);
    let mut agent = TestAgent::with_history(&client, &[]);
    agent.options.store = Some(false);
    let played = agent.run(&Session::new(), ["Hello"], false).await;
    assert_eq!(
        played.response().response_id.as_deref(),
        Some("resp_call_1")
    );
}

/// Puts a note behind the first message.
struct InsertNote;

impl CompactionStrategy for InsertNote {
    fn name(&self) -> &'static str {
        "insert_note"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let note = Entry::new(Message::assistant("note"), Origin::Run);
        messages.entries_mut().insert(1, note);
        Box::pin(std::future::ready(Ok(true)))
    }
}

fn texts(client: &FakeClient) -> Vec<String> {
    let requests = client.requests();
    let sent = requests[0].messages.visible();
    sent.map(Message::text).collect()
}

#[tokio::test]
async fn test_psc_prepared_history_preserves_interleaved_compaction_order() {
    for is_streamed in [false, true] {
        let spy = Spy::with([Message::user("first"), Message::assistant("last")]);
        let client = FakeClient::new([say("done")]);
        let mut agent = TestAgent::new(&client, &[])
            .provider(History::new(spy))
            .each_call();
        agent.compaction.strategy = Some(Arc::new(InsertNote));
        let played = agent.run(&Session::new(), ["Continue"], is_streamed).await;
        assert_eq!(played.response().text(), "done");
        assert_eq!(texts(&client), ["first", "note", "last", "Continue"]);
    }
}

/// Chat middleware that sends only this message.
fn sends(text: &'static str) -> impl agent_framework_core::Middleware<ChatContext> {
    from_fn(move |context: &mut ChatContext, next| {
        context.request.messages = vec![Message::user(text)].into();
        Box::pin(async move { next.run(context).await })
    })
}

#[tokio::test]
async fn test_psc_prepared_history_preserves_upstream_middleware_redaction() {
    for is_streamed in [false, true] {
        let spy = Spy::with([Message::assistant("stored-sensitive-history")]);
        let client = FakeClient::new([say("done")]);
        let agent = TestAgent::new(&client, &[])
            .provider(History::new(spy.clone()))
            .chat(sends("redacted-request"))
            .each_call();
        let input = ["caller-sensitive-request"];
        let played = agent.run(&Session::new(), input, is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(texts(&client), ["redacted-request"]);
        assert_eq!(spy.texts()[1..], ["redacted-request", "done"]);
    }
}

#[tokio::test]
async fn test_psc_persists_provider_finalized_outbound_messages() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = FakeClient::new([say("done")]);
        let agent = TestAgent::new(&client, &[])
            .provider(History::new(spy.clone()))
            .provider(Prepare(|turn: &mut Turn| {
                turn.add_chat_middleware(sends("provider-finalized"));
            }))
            .each_call();
        let played = agent
            .run(&Session::new(), ["caller-original"], is_streamed)
            .await;
        assert_eq!(played.response().text(), "done");
        assert_eq!(spy.log().loads, 1);
        assert_eq!(spy.texts(), ["provider-finalized", "done"]);
    }
}
