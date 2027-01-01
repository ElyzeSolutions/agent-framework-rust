//! What the cache shares, what it keeps, and what happens when the store fails.

use std::sync::{Arc, Mutex};

use agent_framework_clients::{CacheScope, CachedClient, MemoryStore};
use agent_framework_core::types::{
    ChatResponse, Content, ContinuationToken, Error, ErrorKind, FinishReason, Result, UsageDetails,
};
use agent_framework_core::{
    BoxFuture, CacheStore, CallPurpose, ChatClient as _, ChatRequest, Delivery, StopToken, Tool,
};
use agent_framework_testkit::{FakeClient, Logs, answer, in_time, say, tool, update};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::{ask, request};

#[derive(Clone)]
struct Person(Option<&'static str>);

fn from(person: Option<&'static str>) -> ChatRequest {
    let mut request = request("What is my balance?");
    request.call.values.typed_mut().insert(Person(person));
    request
}

fn counting() -> FakeClient {
    FakeClient::new((1..20).map(|number| say(number.to_string())))
}

fn memory() -> MemoryStore {
    MemoryStore::new(1_000_000)
}

#[tokio::test]
async fn persons_never_share_an_answer() {
    let model = counting();
    let scope = CacheScope::by(|request| Some(json!(request.call.values.get::<Person>()?.0)));
    let client = CachedClient::new(model.clone(), memory(), scope);
    let text = async |request| ask(&client, request).await.unwrap().text();

    assert_eq!(text(from(Some("ada"))).await, "1");
    assert_eq!(text(from(Some("bob"))).await, "2");
    assert_eq!(text(from(Some("ada"))).await, "1");
    assert_eq!(text(from(Some("bob"))).await, "2");
    // Without a person nobody knows whose answer it is.
    assert_eq!(text(from(None)).await, "3");
    assert_eq!(text(from(None)).await, "4");
    assert_eq!(text(request("What is my balance?")).await, "5");
    assert_eq!(text(request("What is my balance?")).await, "6");
}

#[tokio::test]
async fn a_scope_never_meets_the_scope_of_everyone() {
    let store = Arc::new(memory());
    let model = counting();
    let everyone = CachedClient::new(model.clone(), Arc::clone(&store), CacheScope::everyone());
    let scope = CacheScope::by(|_| Some(json!("everyone")));
    let named = CachedClient::new(model, store, scope);
    assert_eq!(ask(&everyone, request("hi")).await.unwrap().text(), "1");
    assert_eq!(ask(&named, request("hi")).await.unwrap().text(), "2");
}

#[tokio::test]
async fn an_answer_that_is_not_good_is_never_kept() {
    let ended = |reason| ChatResponse {
        finish_reason: Some(reason),
        ..say("a part")
    };
    let call = Content::function_call("1", "pay", "{}");
    let refusal = serde_json::from_value(json!({
        "type": "text", "text": "I cannot help.", "additional_properties": {"model_output_kind": "refusal"}
    }));
    let refusal: Content = refusal.unwrap();
    let bad = [
        ended(FinishReason::LENGTH),
        ended(FinishReason::CONTENT_FILTER),
        ended(FinishReason::from("something_new")),
        answer(vec![Content::text("Hm."), refusal]),
        answer(vec![Content::error("overloaded")]),
        answer(vec![Content::approval_request("1", call)]),
        ChatResponse {
            conversation_id: Some("conversation".to_owned()),
            ..say("the state of the service")
        },
        ChatResponse {
            continuation_token: Some(ContinuationToken::default()),
            ..say("not finished")
        },
        ChatResponse::default(),
    ];
    for bad in bad {
        for delivery in [Delivery::Whole, Delivery::Streamed] {
            let model = FakeClient::new([bad.clone(), say("good")]);
            let client = CachedClient::new(model, memory(), CacheScope::everyone());
            let first = request("hi").with_delivery(delivery);
            assert_eq!(ask(&client, first).await.unwrap(), bad);
            let second = ask(&client, request("hi")).await.unwrap();
            assert_eq!(second.text(), "good", "kept: {bad:?}");
        }
    }
}

#[tokio::test]
async fn a_request_that_belongs_to_a_state_of_the_service_uses_no_cache() {
    let model = counting();
    let client = CachedClient::new(model.clone(), memory(), CacheScope::everyone());
    let mut unfinished = request("hi");
    unfinished.options.continuation_token = Some(ContinuationToken::default());
    let mut settlement = request("hi");
    settlement.call.purpose = CallPurpose::Settlement;
    for (count, request) in [unfinished, settlement].into_iter().enumerate() {
        ask(&client, request.clone()).await.unwrap();
        ask(&client, request).await.unwrap();
        assert_eq!(model.calls(), 2 * (count + 1));
    }
}

#[tokio::test]
async fn everything_that_the_model_sees_is_in_the_key() {
    let model = counting();
    let client = CachedClient::new(model.clone(), memory(), CacheScope::everyone());
    let with = |change: &dyn Fn(&mut ChatRequest)| {
        let mut request = request("hi");
        change(&mut request);
        request
    };
    let described = |text: &str| {
        let tool = Tool::declaration("tool", text, json!({"type": "object", "properties": {}}));
        with(&move |request| request.options.tools = vec![tool.clone()])
    };
    let requests = [
        with(&|_| {}),
        with(&|request| request.messages = vec![].into()),
        with(&|request| request.options.model = Some("m".to_owned())),
        with(&|request| request.options.instructions = Some("i".into())),
        with(&|request| request.options.temperature = Some(0.5)),
        with(&|request| request.options.user = Some("u".to_owned())),
        described("one"),
        described("two"),
    ];
    for request in &requests {
        ask(&client, request.clone()).await.unwrap();
    }
    assert_eq!(model.calls(), requests.len());
    for (place, request) in requests.into_iter().enumerate() {
        let text = ask(&client, request).await.unwrap().text();
        assert_eq!(text, (place + 1).to_string());
    }
    assert_eq!(model.calls(), 8);
}

/// A store that keeps nothing, fails, or never answers.
#[derive(Clone, Default)]
struct BadStore {
    hangs: bool,
    fails: bool,
    entry: Option<Vec<u8>>,
    keys: Arc<Mutex<Vec<String>>>,
}

impl BadStore {
    async fn end<T>(&self, key: &str, good: T) -> Result<T> {
        self.keys.lock().unwrap().push(key.to_owned());
        if self.hangs {
            std::future::pending::<()>().await;
        }
        if self.fails {
            return Err(Error::new(ErrorKind::ChatClient, "the secret address"));
        }
        Ok(good)
    }
}

impl CacheStore for BadStore {
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Vec<u8>>>> {
        Box::pin(self.end(key, self.entry.clone()))
    }

    fn set<'a>(&'a self, key: &'a str, _value: Vec<u8>) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.end(key, ()))
    }
}

#[tokio::test]
async fn a_store_that_fails_costs_only_the_cache() {
    let logs = Logs::start();
    let bad = [
        BadStore {
            fails: true,
            ..BadStore::default()
        },
        BadStore {
            entry: Some(b"{\"response\": \"private\"".to_vec()),
            ..BadStore::default()
        },
    ];
    for (store, warnings) in bad.into_iter().zip([2, 3]) {
        let client = CachedClient::new(counting(), store, CacheScope::everyone());
        assert_eq!(ask(&client, request("hi")).await.unwrap().text(), "1");
        assert_eq!(logs.warnings().len(), warnings);
    }
    let text = logs.warnings().join("\n");
    assert!(
        !text.contains("secret") && !text.contains("private"),
        "{text}"
    );
}

#[tokio::test]
async fn a_key_does_not_show_what_a_person_wrote() {
    let store = BadStore::default();
    let scope = CacheScope::by(|_| Some(json!("ada@example.com")));
    let client = CachedClient::new(counting(), store.clone(), scope);
    ask(&client, request("my private question")).await.unwrap();
    let keys = store.keys.lock().unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], keys[1]);
    assert_eq!(keys[0].len(), 64);
    assert!(keys[0].chars().all(|letter| letter.is_ascii_hexdigit()));
}

#[tokio::test]
async fn a_stop_ends_the_wait_for_the_store() {
    let store = BadStore {
        hangs: true,
        ..BadStore::default()
    };
    let model = counting();
    let client = CachedClient::new(model.clone(), store, CacheScope::everyone());
    let stop = StopToken::new();
    let mut request = request("hi");
    request.call.stop = stop.clone();
    let work = ask(&client, request);
    let (end, ()) = tokio::join!(work, async { stop.stop("test") });
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(model.calls(), 0);
}

#[tokio::test]
async fn a_whole_answer_and_a_stream_share_an_entry() {
    let mut whole = say("hello");
    whole.response_id = Some("id".to_owned());
    whole.usage_details = Some(UsageDetails::new().with(UsageDetails::INPUT, 3));
    whole.unmeasured_usage_counts.insert("other".to_owned());
    let model = FakeClient::new([whole.clone()]);
    let client = CachedClient::new(model.clone(), memory(), CacheScope::everyone());
    ask(&client, request("hi")).await.unwrap();

    let streamed = request("hi").with_delivery(Delivery::Streamed);
    let mut stream = client.respond(streamed);
    let first = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(first.text(), "hello");
    assert_eq!(in_time(stream.finish()).await.unwrap(), whole);
    assert_eq!(model.calls(), 1);
}

#[tokio::test]
async fn kept_updates_and_joined_ones_have_different_entries() {
    let store = Arc::new(memory());
    let model = FakeClient::new(vec![
        vec![
            update(vec![Content::text("a")]),
            update(vec![Content::text("b")]),
        ];
        2
    ]);
    let joined = CachedClient::new(model.clone(), Arc::clone(&store), CacheScope::everyone());
    let kept = CachedClient::new(model.clone(), store, CacheScope::everyone()).keep_updates();
    for (client, count) in [(&joined, 1), (&kept, 2), (&joined, 1), (&kept, 2)] {
        let calls = model.calls();
        let request = request("hi").with_delivery(Delivery::Streamed);
        let updates = in_time(client.respond(request).collect::<Vec<_>>()).await;
        if model.calls() == calls {
            assert_eq!(updates.len(), count);
        }
    }
    assert_eq!(model.calls(), 2);
}

#[tokio::test]
async fn a_dropped_stream_keeps_nothing() {
    let store = Arc::new(memory());
    let updates = vec![
        update(vec![Content::text("a")]),
        update(vec![Content::text("b")]),
    ];
    let model = FakeClient::new([updates]);
    let client = CachedClient::new(model.clone(), Arc::clone(&store), CacheScope::everyone());
    let request = request("hi").with_delivery(Delivery::Streamed);
    let mut stream = client.respond(request);
    in_time(stream.next()).await.unwrap().unwrap();
    drop(stream);
    assert!(store.is_empty());
    assert_eq!(model.open_requests(), 0);
}

#[tokio::test]
async fn the_code_of_a_tool_is_not_in_the_key() {
    let model = counting();
    let client = CachedClient::new(model.clone(), memory(), CacheScope::everyone());
    for answer in ["one", "two"] {
        let mut request = request("hi");
        request.options.tools = vec![tool("tool", &["a"], |_| answer.to_owned())];
        assert_eq!(ask(&client, request).await.unwrap().text(), "1");
    }
}

/// The first reader wants the whole answer, and the second one a stream.
#[tokio::test]
async fn a_stream_of_a_kept_answer_has_its_text() {
    for streamed in [false, true] {
        let model = FakeClient::new([say("the answer")]);
        let client = CachedClient::new(model.clone(), memory(), CacheScope::everyone());
        let client = if streamed {
            client.keep_updates()
        } else {
            client
        };
        ask(&client, request("hi")).await.unwrap();
        let mut stream = client.respond(request("hi").with_delivery(Delivery::Streamed));
        let mut texts = String::new();
        while let Some(update) = in_time(stream.next()).await {
            texts.push_str(&update.unwrap().text());
        }
        assert_eq!(texts, "the answer");
        assert_eq!(model.calls(), 1);
    }
}
