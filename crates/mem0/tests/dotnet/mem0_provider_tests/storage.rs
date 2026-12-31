//! What Mem0 learns from, and how it forgets.

use agent_framework_core::types::{AgentResponse, Content, Message};
use agent_framework_core::{ContextProvider, FinishedTurn, Session};
use agent_framework_mem0::{LogText, MemoryScope};
use agent_framework_testkit::{FakeTransport, HttpReply, Logs};
use agent_framework_transport::TransportErrorKind;
use http::StatusCode;
use serde_json::json;
use tracing::Level;

use crate::support::{after, before, platform, turn};

fn all_ids() -> MemoryScope {
    MemoryScope::user("the-user")
        .with_application("app")
        .with_agent("agent")
        .with_thread("session")
}

fn broken() -> FakeTransport {
    FakeTransport::new().reply(HttpReply::status(StatusCode::INTERNAL_SERVER_ERROR, ""))
}

fn input() -> Vec<Message> {
    let tool = Message::tool(vec![Content::text("Tool text should be ignored")]);
    vec![
        Message::user("User text"),
        Message::system("System text"),
        tool,
    ]
}

#[tokio::test]
async fn invoked_async_persists_allowed_messages_async() {
    let service = FakeTransport::new();
    let provider = platform(&service).store_for(all_ids());
    after(
        &provider,
        input(),
        vec![Message::assistant("Assistant text")],
    )
    .await
    .unwrap();
    let expected = json!([
        {"role": "user", "content": "User text"},
        {"role": "system", "content": "System text"},
        {"role": "assistant", "content": "Assistant text"},
    ]);
    assert_eq!(service.bodies()[0]["messages"], expected);
}

#[tokio::test]
async fn invoked_async_should_not_throw_when_storage_fails_async() {
    let logs = Logs::start();
    let service = broken();
    let provider = platform(&service)
        .store_for(all_ids())
        .skip_failed_storage();
    after(
        &provider,
        input(),
        vec![Message::assistant("Assistant text")],
    )
    .await
    .unwrap();
    let lines = logs.lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].0, Level::ERROR);
    assert!(lines[0].1.contains("Mem0 did not store the messages"));
}

#[tokio::test]
async fn invoked_async_logs_user_id_based_on_enable_sensitive_telemetry_data_async() {
    for (text, id) in [
        (LogText::Hidden, "<redacted>"),
        (LogText::Shown, "the-user"),
    ] {
        for fails in [false, true] {
            let logs = Logs::start();
            let service = if fails {
                broken()
            } else {
                FakeTransport::new()
            };
            let provider = platform(&service).store_for(all_ids());
            let provider = provider.with_log_text(text.clone()).skip_failed_storage();
            after(&provider, input(), Vec::new()).await.unwrap();
            let lines = logs.lines();
            assert_eq!(lines.len(), usize::from(fails));
            let has_id = |(_, line): &(Level, String)| line.contains(&format!("user_id=\"{id}\""));
            assert!(lines.iter().all(has_id), "{lines:?}");
        }
    }
}

#[tokio::test]
async fn clear_stored_memories_async_sends_delete_with_query_async() {
    let service = FakeTransport::new();
    let provider = platform(&service).store_for(all_ids());
    provider.clear(&Session::new()).await.unwrap();
    let query = "app_id=app&agent_id=agent&run_id=session&user_id=the-user";
    assert_eq!(service.paths(), [format!("DELETE v1/memories/?{query}")]);
}

#[tokio::test]
async fn search_and_clear_use_separate_scopes_when_search_scope_is_cloned_async() {
    let service = FakeTransport::new().reply(HttpReply::json(&json!([])));
    let storage = MemoryScope::user("user").with_thread("current-thread");
    let search = storage.clone().with_thread("other-thread");
    let provider = platform(&service).store_for(storage).search_for(search);
    before(&provider, vec![Message::user("Find earlier notes")])
        .await
        .unwrap();
    provider.clear(&Session::new()).await.unwrap();
    let expected = json!({"user_id": "user", "run_id": "other-thread"});
    assert_eq!(service.bodies()[0]["filters"], expected);
    let delete = "DELETE v1/memories/?run_id=current-thread&user_id=user";
    assert_eq!(service.paths()[1], delete);
}

#[tokio::test]
async fn invoked_async_when_request_is_canceled_propagates_only_caller_cancellation_async() {
    let scope = MemoryScope::new().with_thread("tid");
    let logs = Logs::start();
    let service = FakeTransport::new().reply(HttpReply::Silent);
    let provider = platform(&service)
        .store_for(scope.clone())
        .skip_failed_storage();
    let run = after(
        &provider,
        vec![Message::user("Remember my name.")],
        Vec::new(),
    );
    let limit = std::time::Duration::from_millis(20);
    assert!(tokio::time::timeout(limit, run).await.is_err());
    assert!(service.sent().len() == 1 && logs.lines().is_empty());
    let service = FakeTransport::new().reply(HttpReply::Fail(TransportErrorKind::TimedOut));
    let provider = platform(&service).store_for(scope).skip_failed_storage();
    after(
        &provider,
        vec![Message::user("Remember my name.")],
        Vec::new(),
    )
    .await
    .unwrap();
    assert_eq!(logs.lines().len(), 1);
}

fn with_history() -> FinishedTurn {
    let mut turn = turn(&Session::new(), vec![Message::user("External message")]);
    turn.add_messages("HistorySource", [Message::system("From history")]);
    turn.finish(AgentResponse::new(Vec::new()))
}

#[tokio::test]
async fn invoked_async_default_filter_excludes_non_external_messages_from_storage_async() {
    let service = FakeTransport::new();
    let provider = platform(&service).store_for(all_ids());
    provider.after_run(&with_history()).await.unwrap();
    let expected = json!([{"role": "user", "content": "External message"}]);
    assert_eq!(service.bodies()[0]["messages"], expected);
}

#[tokio::test]
async fn invoked_async_custom_storage_input_filter_overrides_default_async() {
    let service = FakeTransport::new();
    let provider = platform(&service).store_for(all_ids());
    let provider = provider.with_stored_messages(|turn| {
        let context = turn.context.iter().flat_map(|(_, messages)| messages);
        turn.input.iter().chain(context).cloned().collect()
    });
    provider.after_run(&with_history()).await.unwrap();
    let messages = &service.bodies()[0]["messages"];
    assert_eq!(messages.as_array().unwrap().len(), 2);
}
