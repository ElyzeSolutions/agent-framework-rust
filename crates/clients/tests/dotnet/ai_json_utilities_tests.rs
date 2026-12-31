//! `AIJsonUtilitiesTests.cs`, for the key of a cached answer.

use agent_framework_clients::{CacheScope, CachedClient, MemoryStore};
use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatClient as _, ChatOptions, Delivery};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::{Value, json};

use crate::support::request;

/// Options with this JSON of a service, in this order.
fn options(extra: [(&str, Value); 2]) -> ChatOptions {
    let extra = extra.map(|(name, value)| (name.to_owned(), value));
    ChatOptions {
        extra: JsonMap::from_iter(extra),
        ..ChatOptions::default()
    }
}

#[tokio::test]
async fn hash_data_idempotent() {
    let model = FakeClient::new((1..=3).map(|number| say(number.to_string())));
    let client = CachedClient::new(model, MemoryStore::new(100_000), CacheScope::everyone());
    let mut inner = JsonMap::new();
    inner.insert("y".to_owned(), json!(2));
    inner.insert("x".to_owned(), json!(1));
    for (options, answer) in [
        (
            options([("a", json!({"x": 1, "y": 2})), ("b", json!(42))]),
            "1",
        ),
        (
            options([("a", json!({"x": 1, "y": 2})), ("b", json!(42))]),
            "1",
        ),
        (
            options([("b", json!(42)), ("a", Value::Object(inner))]),
            "1",
        ),
        (
            options([("a", json!({"x": 2, "y": 1})), ("b", json!(42))]),
            "2",
        ),
        (
            options([("a", json!({"x": 1, "y": 2})), ("b", json!("42"))]),
            "3",
        ),
        (
            options([("a", json!({"x": 1, "y": 2})), ("b", json!(42))]),
            "1",
        ),
    ] {
        let request = request("hello", options, Delivery::Whole);
        let read = in_time(client.respond(request).finish()).await.unwrap();
        assert_eq!(read.text(), answer);
    }
}
