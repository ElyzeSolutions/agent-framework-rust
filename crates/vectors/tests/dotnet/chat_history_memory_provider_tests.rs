use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::{Clock, ContextProvider, Session, Turn};
use agent_framework_types::{ErrorKind, JsonMap, Message, Role};
use agent_framework_vectors::providers::{ChatMemory, ChatMemoryBuilder, LogData, MemoryScope};
use serde_json::{Value, json};
use tracing::Level;

use crate::support::embedder::Embedder;
use crate::support::logs::{Entry, Logs};
use crate::support::store::Watched;
use crate::support::{added, finish, turn};

const COLLECTION: &str = "testcollection";

fn builder_with(store: &Watched, scope: MemoryScope) -> ChatMemoryBuilder<'_> {
    ChatMemory::builder(store, COLLECTION, 3, move |_| scope.clone().into())
        .embedder(Embedder::same([1.0, 0.0, 0.0]))
}

fn builder(store: &Watched) -> ChatMemoryBuilder<'_> {
    builder_with(store, MemoryScope::user("user1"))
}

fn whole_scope() -> MemoryScope {
    MemoryScope::user("user1")
        .with_application("app1")
        .with_agent("agent1")
        .with_session("session1")
}

/// A run with one question.
fn asking(text: &str) -> Turn {
    turn(&Session::new(), [Message::user(text)])
}

/// Stores one message.
async fn remember(memory: &ChatMemory, text: &str) {
    finish(memory, asking(text), Vec::new()).await;
}

/// A run with a message of the caller and two of other providers.
fn mixed() -> Turn {
    let mut turn = asking("External message");
    let system = |text: &str| Message::system(text);
    turn.add_messages("HistorySource", [system("From history")]);
    turn.add_messages("ContextSource", [system("From context provider")]);
    turn
}

fn contents(records: &[JsonMap]) -> Vec<&str> {
    let texts = records.iter().map(|record| &record["Content"]);
    texts.map(|text| text.as_str().unwrap()).collect()
}

#[tokio::test]
async fn state_keys_returns_default_key_when_no_options_provided() {
    let memory = builder(&Watched::default()).build().unwrap();
    assert_eq!(memory.id(), "ChatHistoryMemoryProvider");
    let mut turn = asking("text");
    memory.before_run(&mut turn).await.unwrap();
    let state = turn.session.state().unwrap();
    let scope = json!({"userId": "user1"});
    let expected = json!({"storageScope": scope, "searchScope": scope});
    assert_eq!(state["ChatHistoryMemoryProvider"], expected);
}

#[tokio::test]
async fn state_keys_returns_custom_key_when_set_via_options() {
    let memory = builder(&Watched::default()).id("custom-key").build();
    let memory = memory.unwrap();
    let mut turn = asking("text");
    memory.before_run(&mut turn).await.unwrap();
    assert!(turn.session.contains("custom-key"));
    assert!(!turn.session.contains("ChatHistoryMemoryProvider"));
}

#[test]
fn constructor_throws_for_invalid_vector_dimensions() {
    let scope = |_: &Session| MemoryScope::user("UID").into();
    let memory = ChatMemory::builder(&Watched::default(), COLLECTION, 0, scope).build();
    assert_eq!(memory.unwrap_err().kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn invoked_async_concurrent_writes_share_collection_initialization_async() {
    let store = Watched::default();
    let memory = builder(&store).build().unwrap();
    tokio::join!(
        remember(&memory, "First page"),
        remember(&memory, "Second page")
    );
    assert_eq!(store.seen().ensured, 1);
    let written = store.written();
    let mut written = contents(&written);
    written.sort_unstable();
    assert_eq!(written, ["First page", "Second page"]);
}

struct Fixed;

impl Clock for Fixed {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_hours(262_968)
    }
}

/// .NET takes the time of the message when it has one. A message has none in Rust and in Python.
#[tokio::test]
async fn invoked_async_upserts_messages_to_collection_async() {
    let store = Watched::default();
    let memory = builder_with(&store, whole_scope()).clock(Fixed);
    let memory = memory.build().unwrap();
    let mut with_values = Message::user("request text").with_id("req-1");
    with_values.author_name = Some("user1".to_owned());
    let mut response = Message::assistant("response text").with_id("resp-1");
    response.author_name = Some("assistant".to_owned());
    let input = [with_values, Message::user("request text nulls")];
    finish(&memory, turn(&Session::new(), input), vec![response]).await;

    assert_eq!(store.seen().ensured, 1);
    assert_eq!(store.seen().upserts.len(), 1);
    let expected = [
        (json!("req-1"), "request text", json!("user1"), "user"),
        (Value::Null, "request text nulls", Value::Null, "user"),
        (
            json!("resp-1"),
            "response text",
            json!("assistant"),
            "assistant",
        ),
    ];
    let written = store.written();
    assert_eq!(written.len(), 3);
    for (record, (id, text, author, role)) in written.iter().zip(expected) {
        let mut record = record.clone();
        assert!(record.remove("Key").unwrap().is_string());
        let expected = json!({
            "MessageId": id,
            "Content": text,
            "AuthorName": author,
            "Role": role,
            "CreatedAt": "2000-01-01T00:00:00.0000000+00:00",
            "ApplicationId": "app1",
            "AgentId": "agent1",
            "SessionId": "session1",
            "UserId": "user1",
        });
        assert_eq!(Value::Object(record), expected);
    }
}

#[tokio::test]
async fn invoked_async_does_not_throw_when_upsert_throws_async() {
    let (logs, _guard) = Logs::start(Level::TRACE);
    let store = Watched::default();
    store.fail(ErrorKind::Integration);
    remember(&builder(&store).build().unwrap(), "request text").await;
    let events = logs.events();
    let is_error = |event: &&Entry| event.level == Level::ERROR;
    assert_eq!(events.iter().filter(is_error).count(), 1);
}

/// Dropping the future is the way of a caller to cancel. A store that reports a cancelled request is a store that failed.
#[tokio::test]
async fn invoked_async_when_provider_cancels_without_caller_cancellation_does_not_throw_async() {
    let store = Watched::default();
    store.fail(ErrorKind::Cancelled);
    remember(&builder(&store).build().unwrap(), "request text").await;
    assert_eq!(store.written().len(), 0);
}

type Shown = fn(&str) -> String;

/// The three ways to treat data of a person, and what the log has in the place of a value.
fn log_data() -> [(LogData, Shown); 3] {
    [
        (LogData::Hidden, |_| "<redacted>".to_owned()),
        (LogData::Shown, str::to_owned),
        (LogData::masked(|_| "***".to_owned()), |_| "***".to_owned()),
    ]
}

#[tokio::test]
async fn invoked_async_redacts_log_data_based_on_options_async() {
    for (data, shown) in log_data() {
        for fails in [false, true] {
            let (logs, _guard) = Logs::start(Level::TRACE);
            let store = Watched::default();
            if fails {
                store.fail(ErrorKind::Integration);
            }
            let memory = builder(&store).log_data(data.clone()).build().unwrap();
            remember(&memory, "request text").await;
            let events = logs.events();
            assert_eq!(events.len(), usize::from(fails));
            for event in &events {
                assert_eq!(event.get("user"), shown("user1"));
                assert!(!format!("{event:?}").contains("request text"));
            }
            let has_user = format!("{events:?}").contains("user1");
            assert_eq!(has_user, fails && shown("user1") == "user1");
        }
    }
}

#[tokio::test]
async fn invoked_async_searches_vector_store_async() {
    let store = Watched::default();
    let memory = builder(&store)
        .max_results(2)
        .prompt("Here is the relevant chat history:\n")
        .build()
        .unwrap();
    for text in ["First stored message", "Second stored message", "Third"] {
        remember(&memory, text).await;
    }
    let mut turn = asking("requesting relevant history");
    memory.before_run(&mut turn).await.unwrap();
    assert_eq!(store.questions(), ["requesting relevant history"]);
    assert_eq!(store.seen().searches[0].top, 2);
    // The new messages of the caller stay as they are, and the memories are one more message with a mark.
    assert_eq!(turn.input, [Message::user("requesting relevant history")]);
    let [(id, messages)] = turn.context() else {
        panic!("one provider adds messages");
    };
    assert_eq!(&**id, "ChatHistoryMemoryProvider");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, Role::USER);
    assert!(
        messages[0]
            .additional_properties
            .contains_key("_attribution")
    );
    assert_eq!(
        messages[0].text(),
        "Here is the relevant chat history:\n\nFirst stored message\nSecond stored message"
    );
}

#[tokio::test]
async fn invoked_async_creates_filter_when_search_scope_provided_async() {
    let store = Watched::default();
    let memory = builder_with(&store, whole_scope()).build().unwrap();
    let mut turn = asking("requesting relevant history");
    memory.before_run(&mut turn).await.unwrap();
    let filter = format!("{:?}", store.seen().searches[0].filter);
    for name in ["app1", "agent1", "session1", "user1"] {
        assert!(
            filter.contains(&format!("Eq(String(\"{name}\"))")),
            "{filter}"
        );
    }
}

/// Another session, another person, another agent or another application does not see the memories.
#[tokio::test]
async fn invoked_async_combined_filter_can_be_compiled_when_multiple_scope_filters_provided_async()
{
    let store = Watched::default();
    let own = builder_with(&store, whole_scope()).build().unwrap();
    remember(&own, "a secret").await;
    let cases = [
        (whole_scope(), true),
        (whole_scope().with_session("other-session"), false),
        (whole_scope().with_user("other"), false),
        (whole_scope().with_agent("other"), false),
        (whole_scope().with_application("other"), false),
        // Fewer names find more.
        (MemoryScope::user("user1"), true),
    ];
    for (scope, is_found) in cases {
        let memory = builder_with(&store, scope.clone()).build().unwrap();
        let mut turn = asking("question");
        memory.before_run(&mut turn).await.unwrap();
        let text = added(&turn).join("\n");
        assert_eq!(text.contains("a secret"), is_found, "{scope:?}");
    }
}

#[tokio::test]
async fn invoking_async_redacts_log_data_based_on_options_async() {
    for (data, shown) in log_data() {
        for fails in [false, true] {
            let store = Watched::default();
            let memory = builder(&store).log_data(data.clone()).build().unwrap();
            remember(&memory, "Name is Caoimhe").await;
            if fails {
                store.fail(ErrorKind::Integration);
            }
            let (logs, _guard) = Logs::start(Level::TRACE);
            let mut turn = asking("Who am I?");
            memory.before_run(&mut turn).await.unwrap();
            let events = logs.events();
            assert_eq!(events.len(), if fails { 1 } else { 2 });
            for event in &events {
                assert_eq!(event.get("user"), shown("user1"));
            }
            if !fails {
                let output = "## Memories\nConsider the following memories when answering user questions:\nName is Caoimhe";
                assert_eq!(events[1].get("input"), shown("Who am I?"));
                assert_eq!(events[1].get("output"), shown(output));
            }
            if shown("user1") != "user1" {
                let text = format!("{events:?}");
                assert!(
                    !text.contains("user1") && !text.contains("Caoimhe"),
                    "{text}"
                );
            }
        }
    }
}

#[tokio::test]
async fn invoking_async_default_filter_excludes_non_external_messages_from_search_async() {
    let store = Watched::default();
    let memory = builder(&store).build().unwrap();
    memory.before_run(&mut mixed()).await.unwrap();
    assert_eq!(store.questions(), ["External message"]);
}

#[tokio::test]
async fn invoking_async_custom_search_input_filter_overrides_default_async() {
    let store = Watched::default();
    let memory = builder(&store).search_filter(|_| true).build().unwrap();
    memory.before_run(&mut mixed()).await.unwrap();
    let questions = store.questions();
    assert_eq!(questions.len(), 1);
    assert!(questions[0].contains("External message"));
    assert!(questions[0].contains("From history"));
}

#[tokio::test]
async fn invoked_async_default_filter_excludes_non_external_messages_from_storage_async() {
    let store = Watched::default();
    let memory = builder(&store).build().unwrap();
    finish(&memory, mixed(), vec![Message::assistant("Response")]).await;
    assert_eq!(contents(&store.written()), ["External message", "Response"]);
}

/// The messages of other providers come first here, as the model sees them.
#[tokio::test]
async fn invoked_async_custom_storage_input_filter_overrides_default_async() {
    let store = Watched::default();
    let memory = builder(&store).input_filter(|_| true).build().unwrap();
    finish(&memory, mixed(), vec![Message::assistant("Response")]).await;
    let expected = [
        "From history",
        "From context provider",
        "External message",
        "Response",
    ];
    assert_eq!(contents(&store.written()), expected);
}

#[tokio::test]
async fn invoking_async_when_provider_cancels_without_caller_cancellation_does_not_throw_async() {
    let store = Watched::default();
    store.fail(ErrorKind::Cancelled);
    let memory = builder(&store).build().unwrap();
    let mut turn = asking("What was discussed?");
    memory.before_run(&mut turn).await.unwrap();
    assert_eq!(turn.input, [Message::user("What was discussed?")]);
    assert_eq!(turn.context().len(), 0);
}

#[tokio::test]
async fn message_invoking_async_before_ai_invoke_no_results_returns_only_input_messages_async() {
    let memory = builder(&Watched::default()).build().unwrap();
    let mut turn = asking("Hello");
    memory.before_run(&mut turn).await.unwrap();
    assert_eq!(turn.input, [Message::user("Hello")]);
    assert_eq!(turn.context().len(), 0);
}
