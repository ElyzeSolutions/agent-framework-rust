//! `Mem0ProviderTests.cs`. A search asks for the memories of the person and of the agent one by one, as in Python.

mod sessions;
mod storage;

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ContextProvider, Session, Turn};
use agent_framework_mem0::{LogText, Mem0Client, Mem0Provider, MemoryScope};
use agent_framework_testkit::{FakeTransport, HttpReply, Logs};
use agent_framework_transport::TransportErrorKind;
use http::StatusCode;
use serde_json::{Value, json};
use tracing::Level;

use crate::support::{added, before, platform, turn};

fn all_ids() -> MemoryScope {
    MemoryScope::user("the-user")
        .with_application("app")
        .with_agent("agent")
        .with_thread("session")
}

fn both(provider: Mem0Provider, scope: MemoryScope) -> Mem0Provider {
    provider.store_for(scope.clone()).search_for(scope)
}

/// A service that knows one name.
fn caoimhe() -> FakeTransport {
    let answer = json!([{"id": "1", "memory": "Name is Caoimhe", "metadata": null, "score": 0.9}]);
    FakeTransport::new().otherwise(HttpReply::json(&answer))
}

fn nothing() -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::json(&json!([])))
}

#[test]
fn constructor_throws_when_base_address_missing() {
    let error = Mem0Client::platform_at("", "key").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("address of Mem0"));
}

#[test]
fn state_keys_returns_default_key_when_no_options_provided() {
    assert_eq!(platform(&FakeTransport::new()).id(), "mem0");
}

#[test]
fn state_keys_returns_custom_key_when_set_via_options() {
    let provider = platform(&FakeTransport::new()).with_id("custom-key");
    assert_eq!(provider.id(), "custom-key");
}

#[tokio::test]
async fn invoking_async_performs_search_and_returns_context_message_async() {
    let logs = Logs::start();
    let service = caoimhe();
    let provider = both(platform(&service), all_ids()).with_log_text(LogText::Shown);
    let turn = before(&provider, vec![Message::user("What is my name?")])
        .await
        .unwrap();
    let bodies = service.bodies();
    let filters = |owner: &str, id: &str| {
        let mut filters = json!({"app_id": "app", "run_id": "session"});
        filters[owner] = json!(id);
        json!({"query": "What is my name?", "filters": filters})
    };
    assert_eq!(
        bodies,
        [filters("user_id", "the-user"), filters("agent_id", "agent")]
    );
    // Both searches found the same memory, so it is there once.
    let (_, messages) = &turn.context()[0];
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text().matches("Name is Caoimhe").count(), 1);
    assert_eq!(
        messages[0].additional_properties["_attribution"]["source_id"],
        "mem0"
    );
    let lines = logs.lines();
    let info: Vec<_> = lines
        .iter()
        .filter(|(level, _)| *level == Level::INFO)
        .collect();
    assert!(info.len() == 1 && info[0].1.contains("count=1"), "{info:?}");
    let trace: Vec<_> = lines
        .iter()
        .filter(|(level, _)| *level == Level::TRACE)
        .collect();
    assert!(
        trace.len() == 1 && trace[0].1.contains("What is my name?"),
        "{trace:?}"
    );
}

#[tokio::test]
async fn invoking_async_redacts_log_data_based_on_options_async() {
    for fails in [false, true] {
        for (text, id) in [
            (LogText::Hidden, "<redacted>"),
            (LogText::changed(|_| "***".to_owned()), "***"),
            (LogText::Shown, "the-user"),
        ] {
            let is_shown = matches!(text, LogText::Shown);
            let service = if fails {
                let status = StatusCode::INTERNAL_SERVER_ERROR;
                FakeTransport::new().otherwise(HttpReply::status(status, "Who am I?"))
            } else {
                caoimhe()
            };
            let scope = MemoryScope::user("the-user").with_thread("session");
            let provider = both(platform(&service), scope).with_log_text(text);
            let logs = Logs::start();
            before(&provider, vec![Message::user("Who am I?")])
                .await
                .unwrap();
            let lines = logs.lines();
            assert_eq!(lines.len(), 2, "{lines:?}");
            for (_, line) in lines {
                assert!(line.contains(&format!("user_id=\"{id}\"")), "{line}");
                if !is_shown {
                    let is_private = |word| line.contains(word);
                    assert!(
                        !["the-user", "Who am I?", "Caoimhe"]
                            .into_iter()
                            .any(is_private),
                        "{line}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn invoking_async_should_not_throw_when_search_fails_async() {
    // An empty body is no JSON.
    let service = FakeTransport::new();
    let logs = Logs::start();
    let provider = both(
        platform(&service),
        MemoryScope::new().with_application("app"),
    );
    let turn = before(&provider, vec![Message::user("Q?")]).await.unwrap();
    assert!(turn.context().is_empty() && turn.tools.is_empty());
    let errors = logs
        .lines()
        .into_iter()
        .filter(|(level, _)| *level == Level::ERROR);
    assert_eq!(errors.count(), 1);
}

#[tokio::test]
async fn invoking_async_when_request_is_canceled_propagates_only_caller_cancellation_async() {
    let scope = MemoryScope::new().with_thread("tid");
    let logs = Logs::start();
    // The caller stops: the request ends, and nobody writes an error.
    let service = FakeTransport::new().reply(HttpReply::Silent);
    let provider = both(platform(&service), scope.clone());
    let run = before(&provider, vec![Message::user("What is my name?")]);
    let limit = std::time::Duration::from_millis(20);
    assert!(tokio::time::timeout(limit, run).await.is_err());
    assert_eq!(service.sent().len(), 1);
    assert_eq!(logs.lines(), []);
    // The request takes too long: the run goes on without memories.
    let service = FakeTransport::new().reply(HttpReply::Fail(TransportErrorKind::TimedOut));
    let provider = both(platform(&service), scope);
    let turn = before(&provider, vec![Message::user("What is my name?")]);
    assert_eq!(turn.await.unwrap().context(), []);
    assert_eq!(
        logs.lines()
            .iter()
            .filter(|(level, _)| *level == Level::ERROR)
            .count(),
        1
    );
}

fn with_history(input: &str) -> Turn {
    let mut turn = turn(&Session::new(), vec![Message::user(input)]);
    turn.add_messages("HistorySource", [Message::system("From history")]);
    turn.add_messages("ContextSource", [Message::system("From context provider")]);
    turn
}

async fn query(provider: Mem0Provider, service: &FakeTransport) -> Value {
    let provider = both(provider, MemoryScope::user("user"));
    let mut turn = with_history("External message");
    provider.before_run(&mut turn).await.unwrap();
    service.bodies()[0]["query"].clone()
}

#[tokio::test]
async fn invoking_async_default_filter_excludes_non_external_messages_from_search_async() {
    let service = nothing();
    assert_eq!(
        query(platform(&service), &service).await,
        "External message"
    );
}

#[tokio::test]
async fn invoking_async_custom_search_input_filter_overrides_default_async() {
    let service = nothing();
    let provider = platform(&service).with_search_input(|turn| {
        let context = turn.context().iter().flat_map(|(_, messages)| messages);
        context.chain(&turn.input).cloned().collect()
    });
    let expected = "From history\nFrom context provider\nExternal message";
    assert_eq!(query(provider, &service).await, expected);
}

#[tokio::test]
async fn message_invoking_async_searches_and_returns_merged_messages_async() {
    let provider = both(platform(&caoimhe()), all_ids());
    let turn = before(&provider, vec![Message::user("What is my name?")])
        .await
        .unwrap();
    assert_eq!(turn.input, [Message::user("What is my name?")]);
    let texts = added(&turn, "mem0");
    assert!(texts.len() == 1 && texts[0].contains("Name is Caoimhe"));
}

#[tokio::test]
async fn message_invoking_async_no_memories_returns_only_input_messages_async() {
    let provider = both(platform(&nothing()), MemoryScope::user("user"));
    let turn = before(&provider, vec![Message::user("Hello")])
        .await
        .unwrap();
    assert_eq!(turn.input, [Message::user("Hello")]);
    assert_eq!(turn.context(), []);
}

#[tokio::test]
async fn message_invoking_async_with_blank_messages_searches_only_non_blank_text_in_order_async() {
    let service = nothing();
    let provider = both(platform(&service), MemoryScope::user("user"));
    let input = ["First topic", " ", "Second topic"]
        .map(Message::user)
        .to_vec();
    let turn = before(&provider, input.clone()).await.unwrap();
    assert_eq!(service.bodies()[0]["query"], "First topic\nSecond topic");
    assert_eq!(turn.input, input);
}

#[tokio::test]
async fn message_invoking_async_default_filter_excludes_non_external_messages_async() {
    let service = nothing();
    assert_eq!(
        query(platform(&service), &service).await,
        "External message"
    );
}
