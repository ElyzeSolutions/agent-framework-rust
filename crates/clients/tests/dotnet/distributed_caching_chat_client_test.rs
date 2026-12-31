use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_clients::{CacheScope, CachedClient, MemoryStore};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, FinishReason, Message, OtherContent, Result, Role,
    UsageDetails,
};
use agent_framework_core::{BoxFuture, CacheStore, ChatClient as _, ChatOptions, Delivery};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, say, update};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::support::{failure, part, read, request};

type Store = Arc<MemoryStore>;

fn store() -> Store {
    Arc::new(MemoryStore::new(1_000_000))
}

fn cached(client: &FakeClient, store: &Store) -> CachedClient {
    CachedClient::new(client.clone(), Arc::clone(store), CacheScope::everyone())
}

async fn ask(client: &CachedClient, text: &str, options: &ChatOptions) -> ChatResponse {
    let request = request(text, options.clone(), Delivery::Whole);
    in_time(client.respond(request).finish()).await.unwrap()
}

async fn ask_streamed(
    client: &CachedClient,
    text: &str,
    options: &ChatOptions,
) -> Vec<ChatResponseUpdate> {
    let request = request(text, options.clone(), Delivery::Streamed);
    let (updates, end) = read(client.respond(request)).await;
    end.unwrap();
    updates
}

fn conversation(is_set: bool) -> ChatOptions {
    ChatOptions {
        conversation_id: is_set.then(|| "123".to_owned()),
        ..ChatOptions::default()
    }
}

fn with_key(value: &str) -> ChatOptions {
    let mut options = ChatOptions::default();
    let properties = &mut options.additional_properties;
    properties.insert("someKey".to_owned(), json!(value));
    options
}

/// A model that says how often somebody asked it.
fn counting() -> FakeClient {
    FakeClient::new((1..10).map(|number| say(number.to_string())))
}

#[tokio::test]
async fn caches_success_results_async() {
    for (has_conversation, has_rule) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let options = conversation(has_conversation);
        let arguments = json!({
            "arg1": "value1", "arg2": 123, "arg3": 123.4, "arg4": true, "arg5": false, "arg6": null
        });
        let call = Content::function_call("someCallId", "functionName", arguments.to_string());
        let usage = UsageDetails::new()
            .with(UsageDetails::INPUT, 123)
            .with(UsageDetails::OUTPUT, 456)
            .with(UsageDetails::TOTAL, 99999)
            .with("someValue", 1_234_567);
        let mut message = Message::new(Role::from("fakeRole"), vec![call]);
        message = message.with_property("a", "b");
        let mut expected = ChatResponse::new(vec![message]);
        expected.response_id = Some("someId".to_owned());
        expected.usage_details = Some(usage);
        expected.created_at = Some("2026-12-31T00:00:00Z".to_owned());
        expected.model = Some("someModel".to_owned());
        let properties = json!({"key1": "value1", "key2": 123});
        expected.additional_properties = properties.as_object().unwrap().clone();

        let inner = FakeClient::new(vec![expected.clone(); 3]);
        let mut client = cached(&inner, &store());
        let asked = Arc::new(AtomicUsize::new(0));
        if has_rule {
            let asked = Arc::clone(&asked);
            // Every second request may use the cache.
            client =
                client.when(move |_| (asked.fetch_add(1, Ordering::SeqCst) + 1).is_multiple_of(2));
        }
        assert_eq!(ask(&client, "some input", &options).await, expected);
        assert_eq!(inner.calls(), 1);

        assert_eq!(ask(&client, "some input", &options).await, expected);
        let expected_calls = if has_conversation || has_rule { 2 } else { 1 };
        assert_eq!(inner.calls(), expected_calls);

        ask(&client, "some modified input", &options).await;
        assert_eq!(inner.calls(), expected_calls + 1);
        // A request of a conversation never gets to the rule.
        let expected_asked = if has_rule && !has_conversation { 3 } else { 0 };
        assert_eq!(asked.load(Ordering::SeqCst), expected_asked);
    }
}

#[tokio::test]
async fn allows_concurrent_calls_async() {
    allows_concurrent_calls(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_allows_concurrent_calls_async() {
    allows_concurrent_calls(Delivery::Streamed).await;
}

async fn allows_concurrent_calls(delivery: Delivery) {
    let inner = FakeClient::new(vec![say("Hello"); 2]);
    // The first two reads of the store meet, so both requests see that nothing is there.
    let store = MeetingStore {
        store: store(),
        meeting: tokio::sync::Barrier::new(2),
        reads: AtomicUsize::new(0),
    };
    let client = CachedClient::new(inner.clone(), store, CacheScope::everyone());
    let ask = || client.respond(request("some input", ChatOptions::default(), delivery));

    let (one, two) = tokio::join!(read(ask()), read(ask()));
    assert_eq!(inner.calls(), 2);
    assert_eq!(one.1.unwrap().text(), "Hello");
    assert_eq!(two.1.unwrap().text(), "Hello");

    let (_, three) = read(ask()).await;
    assert_eq!(three.unwrap().text(), "Hello");
    assert_eq!(inner.calls(), 2);
}

struct MeetingStore {
    store: Store,
    meeting: tokio::sync::Barrier,
    reads: AtomicUsize,
}

impl CacheStore for MeetingStore {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>>> {
        Box::pin(async move {
            let found = self.store.get(key).await;
            if self.reads.fetch_add(1, Ordering::SeqCst) < 2 {
                self.meeting.wait().await;
            }
            found
        })
    }

    fn set<'a>(&'a self, key: &'a str, value: Vec<u8>) -> BoxFuture<'a, Result<()>> {
        self.store.set(key, value)
    }
}

#[tokio::test]
async fn does_not_cache_exception_results_async() {
    let inner = FakeClient::new(vec![failure("some failure"); 2]);
    let client = cached(&inner, &store());
    for calls in 1..=2 {
        let request = request("abc", ChatOptions::default(), Delivery::Whole);
        let error = in_time(client.respond(request).finish()).await.unwrap_err();
        assert_eq!(error.message(), "some failure");
        assert_eq!(inner.calls(), calls);
    }
}

#[tokio::test]
async fn does_not_cache_canceled_results_async() {
    does_not_cache_canceled_results(Delivery::Whole).await;
}

#[tokio::test]
async fn streaming_does_not_cache_canceled_results_async() {
    does_not_cache_canceled_results(Delivery::Streamed).await;
}

async fn does_not_cache_canceled_results(delivery: Delivery) {
    let inner = FakeClient::new([
        Reply::Silent(vec![part("A bad")]),
        Reply::Whole(say("A good result")),
    ]);
    let store = store();
    let client = cached(&inner, &store);
    let ask = || client.respond(request("abc", ChatOptions::default(), delivery));

    let mut first = ask();
    if delivery == Delivery::Streamed {
        let update = in_time(first.next()).await.unwrap().unwrap();
        assert_eq!(update.text(), "A bad");
    } else {
        // It waits for the model now.
        let wait = std::time::Duration::from_millis(20);
        assert!(tokio::time::timeout(wait, first.next()).await.is_err());
    }
    assert_eq!(inner.calls(), 1);
    in_time(first.close()).await.unwrap();
    assert!(store.is_empty());
    assert_eq!(inner.open_requests(), 0);

    let (_, second) = read(ask()).await;
    assert_eq!(second.unwrap().text(), "A good result");
    assert_eq!(inner.calls(), 2);
}

#[tokio::test]
async fn streaming_caches_success_results_async() {
    for has_conversation in [false, true] {
        let options = conversation(has_conversation);
        let call = Content::function_call("someCallId", "someFn", r#"{"arg1":"value1"}"#);
        let usage = UsageDetails::new()
            .with(UsageDetails::INPUT, 123)
            .with(UsageDetails::OUTPUT, 456)
            .with(UsageDetails::TOTAL, 99999);
        let mut first = update(vec![call.clone(), Content::usage(usage.clone())]);
        first.role = Some(Role::from("fakeRole2"));
        let actual = vec![first];

        let inner = FakeClient::new(vec![actual.clone(); 3]);
        let client = cached(&inner, &store());
        assert_eq!(ask_streamed(&client, "some input", &options).await, actual);
        assert_eq!(inner.calls(), 1);

        let second = ask_streamed(&client, "some input", &options).await;
        if has_conversation {
            assert_eq!(inner.calls(), 2);
            assert_eq!(second, actual);
        } else {
            assert_eq!(inner.calls(), 1);
            // The counts are the last part of the message. .NET gives them in an update of their own.
            let contents: Vec<_> = second.iter().map(|update| &update.contents).collect();
            assert_eq!(contents, [&vec![call, Content::usage(usage)]]);
            assert_eq!(second[0].role, Some(Role::from("fakeRole2")));
        }

        ask_streamed(&client, "some modified input", &options).await;
        assert_eq!(inner.calls(), if has_conversation { 3 } else { 2 });
    }
}

#[tokio::test]
async fn streaming_coalesces_consecutive_text_chunks_async() {
    let updates = vec![
        part("This"),
        part(" becomes one chunk"),
        update(vec![Content::function_call("callId1", "separator", "{}")]),
        part("... and this"),
        part(" becomes another"),
        part(" one."),
    ];
    for joins in [true, false] {
        let inner = FakeClient::new([updates.clone()]);
        let mut client = cached(&inner, &store());
        if !joins {
            client = client.keep_updates();
        }
        let options = ChatOptions::default();
        ask_streamed(&client, "some input", &options).await;
        let again = ask_streamed(&client, "some input", &options).await;
        assert_eq!(inner.calls(), 1);
        if joins {
            assert_eq!(again.len(), 1);
            let contents = &again[0].contents;
            assert_eq!(contents.len(), 3);
            assert_eq!(contents[0].as_text(), Some("This becomes one chunk"));
            assert!(contents[1].as_function_call().is_some());
            let text = "... and this becomes another one.";
            assert_eq!(contents[2].as_text(), Some(text));
        } else {
            assert_eq!(again, updates);
        }
    }
}

#[tokio::test]
async fn streaming_coalescing_propagates_metadata_async() {
    let mut third = part("how ");
    let mut last = part("are you?");
    for (update, names) in [(&mut third, ["a", "c"]), (&mut last, ["e", "g"])] {
        for name in names {
            let properties = &mut update.contents[0].additional_properties;
            properties.insert(name.to_owned(), json!("value"));
        }
    }
    last.created_at = Some("2024-10-11T19:23:36.0152137Z".to_owned());
    last.response_id = Some("12345".to_owned());
    last.message_id = Some("someMessageId123".to_owned());
    last.author_name = Some("Someone".to_owned());
    // .NET ends this answer with `length`. A cut answer is never kept here.
    last.finish_reason = Some(FinishReason::STOP);

    let inner = FakeClient::new([vec![part("Hello"), part(" world, "), third, last]]);
    let client = cached(&inner, &store());
    let options = ChatOptions::default();
    ask_streamed(&client, "some input", &options).await;
    let again = ask_streamed(&client, "some input", &options).await;

    assert_eq!(inner.calls(), 1);
    assert_eq!(again.len(), 1);
    let item = &again[0];
    assert_eq!(item.text(), "Hello world, how are you?");
    assert_eq!(item.contents.len(), 1);
    assert_eq!(item.response_id.as_deref(), Some("12345"));
    assert_eq!(item.message_id.as_deref(), Some("someMessageId123"));
    assert_eq!(item.author_name.as_deref(), Some("Someone"));
    assert_eq!(item.finish_reason, Some(FinishReason::STOP));
    let created = Some("2024-10-11T19:23:36.0152137Z");
    assert_eq!(item.created_at.as_deref(), created);
}

#[tokio::test]
async fn streaming_does_not_cache_exception_results_async() {
    let broken = Reply::Broken(vec![part("Chunk 1")], failure("some failure"));
    let inner = FakeClient::new(vec![broken; 2]);
    let client = cached(&inner, &store());
    for calls in 1..=2 {
        let request = request("abc", ChatOptions::default(), Delivery::Streamed);
        let (updates, end) = read(client.respond(request)).await;
        assert_eq!(updates, [part("Chunk 1")]);
        assert_eq!(end.unwrap_err().message(), "some failure");
        assert_eq!(inner.calls(), calls);
    }
}

/// A model that says the value of `someKey`.
fn says_the_key() -> FakeClient {
    let reply = Reply::decide(|request| {
        let value = &request.options.additional_properties["someKey"];
        say(value.as_str().unwrap())
    });
    FakeClient::new(vec![reply; 4])
}

#[tokio::test]
async fn cache_key_varies_by_chat_options_async() {
    let inner = says_the_key();
    let client = cached(&inner, &store());
    let first = ask(&client, "", &with_key("value 1")).await;
    let second = ask(&client, "", &with_key("value 1")).await;
    assert_eq!(inner.calls(), 1);
    assert_eq!([first.text(), second.text()], ["value 1", "value 1"]);

    let third = ask(&client, "", &with_key("value 1")).await;
    let fourth = ask(&client, "", &with_key("value 2")).await;
    assert_eq!(inner.calls(), 2);
    assert_eq!([third.text(), fourth.text()], ["value 1", "value 2"]);
}

#[tokio::test]
async fn cache_key_varies_by_additional_key_values_async() {
    let inner = counting();
    let store = store();
    let options = ChatOptions::default();
    let plain = cached(&inner, &store);
    assert_eq!(ask(&plain, "", &options).await.text(), "1");
    assert_eq!(ask(&plain, "", &options).await.text(), "1");

    let extra = cached(&inner, &store).with_key_values(vec![json!("extraKey")]);
    assert_eq!(ask(&extra, "", &options).await.text(), "2");
    assert_eq!(ask(&extra, "", &options).await.text(), "2");

    let without = extra.with_key_values(Vec::new());
    assert_eq!(ask(&without, "", &options).await.text(), "1");
    assert_eq!(inner.calls(), 2);
}

/// In .NET a subclass changes the key. Here the scope does it.
#[tokio::test]
async fn subclass_can_override_cache_key_to_vary_by_chat_options_async() {
    let inner = says_the_key();
    let scope = CacheScope::by(|request| {
        let properties = &request.options.additional_properties;
        properties.get("someKey").cloned()
    });
    let client = CachedClient::new(inner.clone(), store(), scope);
    let first = ask(&client, "", &with_key("value 1")).await;
    let second = ask(&client, "", &with_key("value 2")).await;
    assert_eq!(inner.calls(), 2);
    assert_eq!([first.text(), second.text()], ["value 1", "value 2"]);
}

#[tokio::test]
async fn can_cache_custom_content_types_async() {
    let custom = |name: &str, fields: serde_json::Value| {
        let kind = agent_framework_core::types::ContentKind::Other(OtherContent {
            type_name: name.to_owned(),
            fields: fields.as_object().unwrap().clone(),
        });
        Content::new(kind)
    };
    let expected = answer(vec![
        custom(
            "CustomAIContent1",
            json!({"text": "Hello", "date": "2026-12-31"}),
        ),
        custom("CustomAIContent2", json!({"text": "Goodbye", "number": 42})),
    ]);
    let inner = FakeClient::new([expected.clone()]);
    let client = cached(&inner, &store());
    let options = ChatOptions::default();
    assert_eq!(ask(&client, "some input", &options).await, expected);
    assert_eq!(ask(&client, "some input", &options).await, expected);
    assert_eq!(inner.calls(), 1);
}
