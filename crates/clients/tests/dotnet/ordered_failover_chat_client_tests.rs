use std::sync::{Arc, Mutex};

use agent_framework_clients::{ChatLayers as _, FailoverClient, OrderedRouter};
use agent_framework_core::types::{ChatResponse, ErrorKind};
use agent_framework_core::{ChatClient as _, ChatOptions, ClientInfo, Delivery, StopToken};
use agent_framework_testkit::{FakeClient, Reply, in_time, say};
use futures_util::future::join_all;

use crate::support::{
    Closing, Shared, WAYS, failing, failure, request, say_hi, say_hi_until, shared,
};

fn ordered(clients: &[&FakeClient]) -> FailoverClient {
    FailoverClient::ordered(clients.iter().map(|client| shared(client))).unwrap()
}

#[test]
fn ordered_failover_rejects_missing_clients() {
    let error = FailoverClient::ordered([]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn ordered_failover_tries_clients_in_order_and_skips_failures() {
    let first = failing(&failure("first failed"));
    let second = FakeClient::new([say("ok")]);
    let client = ordered(&[&first, &second]);
    let response = say_hi(&client, Delivery::Whole).await.unwrap();
    assert_eq!(response, say("ok"));
    assert_eq!([first.calls(), second.calls()], [1, 1]);
}

/// A model that writes its name into the list and gives this answer.
fn named(name: &'static str, calls: &Arc<Mutex<Vec<&'static str>>>, replies: Vec<Reply>) -> Shared {
    let replies = replies.into_iter().map(|reply| {
        let calls = Arc::clone(calls);
        Reply::decide(move |_| {
            calls.lock().unwrap().push(name);
            reply.clone()
        })
    });
    Arc::new(FakeClient::new(replies))
}

#[tokio::test]
async fn ordered_failover_invokes_repeated_client_once_per_position() {
    let calls = Arc::default();
    let first = named(
        "first",
        &calls,
        vec![failure("first failed").into(), say("ok").into()],
    );
    let second = named("second", &calls, vec![failure("second failed").into()]);
    let client = FailoverClient::ordered([Arc::clone(&first), second, first]).unwrap();
    let response = say_hi(&client, Delivery::Whole).await.unwrap();
    assert_eq!(response, say("ok"));
    assert_eq!(*calls.lock().unwrap(), ["first", "second", "first"]);
}

#[tokio::test]
async fn ordered_failover_repeated_client_exhaustion_rethrows_last_failure() {
    let inner = FakeClient::new([failure("failure 1"), failure("failure 2")]);
    let same = shared(&inner);
    let client = FailoverClient::ordered([Arc::clone(&same), same]).unwrap();
    let error = say_hi(&client, Delivery::Whole).await.unwrap_err();
    assert_eq!(inner.calls(), 2);
    assert_eq!(error.message(), "failure 2");
}

#[tokio::test]
async fn ordered_failover_exhaustion_rethrows_last_failure() {
    let first = failing(&failure("first"));
    let second = failing(&failure("second"));
    let client = ordered(&[&first, &second]);
    let error = say_hi(&client, Delivery::Whole).await.unwrap_err();
    assert_eq!(error.message(), "second");
}

#[tokio::test]
async fn ordered_failover_state_is_scoped_to_one_request() {
    let first = failing(&failure("failed"));
    let second = FakeClient::default();
    let client = ordered(&[&first, &second]);
    say_hi(&client, Delivery::Whole).await.unwrap();
    say_hi(&client, Delivery::Whole).await.unwrap();
    assert_eq!(first.calls(), 2);
}

#[tokio::test]
async fn ordered_failover_concurrent_requests_have_independent_state() {
    let first = failing(&failure("failed"));
    let second = FakeClient::default();
    let client = ordered(&[&first, &second]);
    // All start before one of them reaches its second client: `join_all` asks each one once, and a try ends with a pause.
    let requests = (0..10).map(|_| say_hi(&client, Delivery::Whole));
    let responses = in_time(join_all(requests)).await;
    assert!(responses.iter().all(Result::is_ok));
    assert_eq!([first.calls(), second.calls()], [10, 10]);
}

#[tokio::test]
async fn ordered_failover_snapshots_configured_clients() {
    let inner = FakeClient::new([say("ok")]);
    let mut clients = vec![shared(&inner)];
    let router = OrderedRouter::new(clients.iter().cloned()).unwrap();
    let client = FailoverClient::new(router.leave_open(), ClientInfo::default());
    clients.clear();
    let response = say_hi(&client, Delivery::Whole).await.unwrap();
    assert_eq!(response, say("ok"));
}

#[tokio::test]
async fn ordered_failover_uses_each_configured_client() {
    let first = failing(&failure("failed"));
    let second = FakeClient::new([ChatResponse::default()]);
    let configured = [(&first, "first"), (&second, "second")].map(|(client, model)| {
        let layers = client.clone().layers();
        layers
            .configure(|options| options.model = Some(model.to_owned()))
            .build()
    });
    let client = FailoverClient::ordered(configured).unwrap();
    let options = ChatOptions {
        instructions: Some("caller".into()),
        model: Some("request".to_owned()),
        ..ChatOptions::default()
    };
    let request = request("hi", options, Delivery::Whole);
    in_time(client.respond(request).finish()).await.unwrap();
    for (client, model) in [(&first, "first"), (&second, "second")] {
        let options = client.requests().remove(0).options;
        assert_eq!(options.model.as_deref(), Some(model));
        assert_eq!(options.instructions, Some("caller".into()));
    }
}

#[tokio::test]
async fn ordered_failover_streaming_falls_back_before_first_update() {
    let first = failing(&failure("failed"));
    let second = FakeClient::new([say("ok")]);
    let client = ordered(&[&first, &second]);
    let response = say_hi(&client, Delivery::Streamed).await.unwrap();
    assert_eq!(response.text(), "ok");
}

#[tokio::test]
async fn ordered_failover_cancellation_does_not_fallback() {
    for delivery in WAYS {
        let first = failing(&failure("failed"));
        let second = FakeClient::default();
        let client = ordered(&[&first, &second]);
        let stop = StopToken::new();
        stop.stop("test");
        let error = say_hi_until(&client, delivery, &stop).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert_eq!(second.calls(), 0);
    }
}

#[tokio::test]
async fn ordered_failover_disposes_each_client_once() {
    let (one, other) = (Closing::default(), Closing::default());
    let same: Shared = Arc::new(one.clone());
    // A second call of `close` does nothing in the client itself, so the router does not count its own calls.
    let clients: [Shared; 3] = [Arc::clone(&same), Arc::new(other.clone()), same];
    let client = FailoverClient::ordered(clients).unwrap();
    client.close().await.unwrap();
    assert_eq!([one.closed(), other.closed()], [1, 1]);
}

#[tokio::test]
async fn ordered_failover_leave_open_does_not_dispose_inner_clients() {
    let inner = Closing::default();
    let clients: [Shared; 1] = [Arc::new(inner.clone())];
    let router = OrderedRouter::new(clients).unwrap().leave_open();
    let client = FailoverClient::new(router, ClientInfo::default());
    client.close().await.unwrap();
    assert_eq!(inner.closed(), 0);
}

#[tokio::test]
async fn nested_routers_return_leaf_response() {
    let leaf = FakeClient::new([say("ok")]);
    let inner: Shared = Arc::new(ordered(&[&leaf]));
    let outer = FailoverClient::ordered([inner]).unwrap();
    let response = say_hi(&outer, Delivery::Whole).await.unwrap();
    assert_eq!(response, say("ok"));
}
