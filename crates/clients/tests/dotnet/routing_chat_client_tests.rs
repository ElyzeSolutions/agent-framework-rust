use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_clients::{RoutingClient, router_fn};
use agent_framework_core::types::Message;
use agent_framework_core::{ChatClient as _, ChatOptions, ClientInfo, Delivery, StopToken};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::support::{Closing, Shared, failing, failure, request, say_hi, shared};

#[tokio::test]
async fn create_selects_client_for_request() {
    let selected = FakeClient::new([say("ok")]);
    let client = shared(&selected);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&seen);
    let router = router_fn(move |context| {
        observed.lock().unwrap().push(context.request.clone());
        context.request.options.model = Some("selected".to_owned());
        let client = Arc::clone(&client);
        Box::pin(async move { Ok(client) })
    });
    let routing = RoutingClient::new(router, ClientInfo::default());

    let options = ChatOptions {
        model: Some("request".to_owned()),
        ..ChatOptions::default()
    };
    let mut request = request("hi", options, Delivery::Whole);
    let stop = StopToken::new();
    request.call.stop = stop.clone();
    let response = in_time(routing.respond(request.clone()).finish()).await;

    assert_eq!(response.unwrap(), say("ok"));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let texts: Vec<_> = seen[0].messages.visible().map(Message::text).collect();
    assert_eq!(texts, ["hi"]);
    let forwarded = selected.requests().remove(0);
    assert_eq!(forwarded.options.model.as_deref(), Some("selected"));
    assert_eq!(request.options.model.as_deref(), Some("request"));
    // The router and the client see the stop of the caller.
    stop.stop("test");
    assert!(seen[0].call.stop.is_stopped());
    assert!(forwarded.call.stop.is_stopped());
}

#[tokio::test]
async fn create_does_not_reselect_after_failure() {
    let expected = failure("failed");
    let client = shared(&failing(&expected));
    let selections = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&selections);
    let router = router_fn(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        let client = Arc::clone(&client);
        Box::pin(async move { Ok(client) })
    });
    let routing = RoutingClient::new(router, ClientInfo::default());
    let error = say_hi(&routing, Delivery::Whole).await.unwrap_err();
    assert!(error.is_same(&expected));
    assert_eq!(selections.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn create_does_not_dispose_selected_client() {
    let selected = Closing::default();
    let client: Shared = Arc::new(selected.clone());
    let router = router_fn(move |_| {
        let client = Arc::clone(&client);
        Box::pin(async move { Ok(client) })
    });
    let routing = RoutingClient::new(router, ClientInfo::default());
    say_hi(&routing, Delivery::Whole).await.unwrap();
    routing.close().await.unwrap();
    assert_eq!(selected.closed(), 0);
}
