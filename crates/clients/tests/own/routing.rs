//! Several clients behind one, in the cases that Microsoft does not test.

use std::sync::Arc;

use agent_framework_clients::{FailoverClient, SemanticRouter, router_fn};
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ChatClient, ClientInfo, Delivery, StateId, StopToken, Tool};
use agent_framework_testkit::{FakeClient, Logs, Reply, in_time, say};
use agent_framework_transport::ServiceError;
use http::{HeaderMap, StatusCode};
use serde_json::json;

use crate::{ask, request};

type Shared = Arc<dyn ChatClient>;

fn common(clients: &[Shared]) -> ClientInfo {
    ClientInfo::common(clients.iter().map(ChatClient::info)).unwrap()
}

fn with_info(change: impl FnOnce(&mut ClientInfo)) -> Shared {
    let mut info = ClientInfo {
        provider: "one".into(),
        model: Some("model".to_owned()),
        server_address: Some("host".to_owned()),
        ..ClientInfo::default()
    };
    change(&mut info);
    Arc::new(FakeClient::default().with_info(info))
}

#[test]
fn shared_facts_are_only_what_is_true_for_all() {
    let same = common(&[with_info(|_| {}), with_info(|_| {})]);
    assert_eq!(same.provider, "one");
    assert_eq!(same.model.as_deref(), Some("model"));
    assert_eq!(same.server_address.as_deref(), Some("host"));

    let other = with_info(|info| {
        info.provider = "two".into();
        info.model = None;
        info.server_address = None;
        info.stores_by_default = true;
        info.has_no_streams = true;
        info.session_keys = &["handle"];
    });
    let mixed = common(&[with_info(|_| {}), other]);
    assert_eq!(mixed.provider, "");
    assert_eq!([mixed.model, mixed.server_address], [None, None]);
    assert!(mixed.stores_by_default && mixed.has_no_streams);
    assert_eq!(mixed.session_keys, ["handle"]);
}

/// Each request can reach each client, so the place of the one that remembers makes no difference.
#[test]
fn the_memories_of_all_clients_count() {
    let id = StateId::new();
    let remembers = with_info(|info| info.state_ids = vec![id.clone()]);
    let plain = with_info(|_| {});
    for clients in [
        [Arc::clone(&plain), Arc::clone(&remembers)],
        [remembers, plain],
    ] {
        let client = FailoverClient::ordered(clients).unwrap();
        assert_eq!(client.info().state_ids, std::slice::from_ref(&id));
    }
}

#[test]
fn clients_with_different_handles_need_an_answer_of_the_program() {
    let one = with_info(|info| info.session_keys = &["one"]);
    let two = with_info(|info| info.session_keys = &["two"]);
    let error = FailoverClient::ordered([one, two]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn a_stop_ends_a_router_that_waits() {
    let router = router_fn(|_| Box::pin(std::future::pending()));
    let client = FailoverClient::new(router, ClientInfo::default());
    let mut request = request("hi");
    let stop = StopToken::new();
    request.call.stop = stop.clone();
    let (end, ()) = tokio::join!(ask(&client, request), async { stop.stop("test") });
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn a_dropped_stream_ends_the_request_of_the_client() {
    let model = FakeClient::new([Reply::Silent(vec![agent_framework_testkit::update(vec![
        Content::text("a"),
    ])])]);
    let client = FailoverClient::ordered([Arc::new(model.clone()) as Shared]).unwrap();
    let mut stream = client.respond(request("hi").with_delivery(Delivery::Streamed));
    in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(model.open_requests(), 1);
    drop(stream);
    assert_eq!(model.open_requests(), 0);
}

#[tokio::test]
async fn the_log_of_a_failure_has_no_text_of_the_error() {
    let logs = Logs::start();
    let failing = FakeClient::new([Error::new(ErrorKind::ChatClient, "private")]);
    let working = FakeClient::new([say("ok")]);
    let clients: [Shared; 2] = [Arc::new(failing), Arc::new(working)];
    let client = FailoverClient::ordered(clients).unwrap();
    ask(&client, request("hi")).await.unwrap();
    let warnings = logs.warnings();
    assert_eq!(warnings.len(), 1);
    assert!(!warnings[0].contains("private"), "{warnings:?}");
}

/// Gives one vector too few, or vectors with different lengths.
struct Broken(&'static [&'static [f32]]);

impl EmbeddingClient for Broken {
    fn embed<'a>(
        &'a self,
        _inputs: &'a [Content],
        _options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let vectors = self.0.iter().map(|vector| vector.to_vec()).collect();
        Box::pin(std::future::ready(Ok(vectors)))
    }
}

#[tokio::test]
async fn unusable_vectors_are_an_error() {
    let model: Shared = Arc::new(FakeClient::default());
    let vectors: [&'static [&'static [f32]]; 3] = [&[&[1.0]], &[&[1.0], &[1.0, 2.0]], &[&[], &[]]];
    for vectors in vectors {
        let router = SemanticRouter::builder(Broken(vectors), Arc::clone(&model))
            .client(Arc::clone(&model), ["one", "two"])
            .build()
            .unwrap();
        let client = FailoverClient::new(router, ClientInfo::default());
        let error = ask(&client, request("hi")).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
}

#[tokio::test]
async fn a_question_without_text_goes_to_the_default_client() {
    let default = FakeClient::new([say("default")]);
    let router = SemanticRouter::builder(Broken(&[]), Arc::new(default))
        .client(Arc::new(FakeClient::default()), ["example"])
        .build()
        .unwrap();
    let client = FailoverClient::new(router, ClientInfo::default());
    let mut request = request(" ");
    request.messages.push(Message::assistant("example"));
    assert_eq!(ask(&client, request).await.unwrap().text(), "default");
}

fn refusal(status: StatusCode) -> Error {
    let error = ServiceError::new(status, HeaderMap::new(), "");
    Error::new(ErrorKind::ChatClient, "refused").with_source(error)
}

/// A tool of the service can have sent or paid something before its answer got lost.
#[tokio::test]
async fn a_tool_of_the_service_does_not_run_again() {
    let lost = || Error::new(ErrorKind::ChatClient, "the connection was lost");
    for (error, may_repeat, tries) in [
        (lost(), false, 0),
        (refusal(StatusCode::INTERNAL_SERVER_ERROR), false, 0),
        // The service did not begin.
        (refusal(StatusCode::TOO_MANY_REQUESTS), false, 1),
        (lost(), true, 1),
    ] {
        let first = FakeClient::new([error]);
        let second = FakeClient::new([say("second")]);
        let clients: [Shared; 2] = [Arc::new(first), Arc::new(second.clone())];
        let mut client = FailoverClient::ordered(clients).unwrap();
        if may_repeat {
            client = client.repeat_service_tools();
        }
        let mut request = request("hi");
        let search = json!({"type": "web_search"});
        request.options.tools = vec![Tool::service(search.as_object().unwrap().clone())];
        let end = ask(&client, request).await;
        assert_eq!(second.calls(), tries);
        assert_eq!(end.is_ok(), tries == 1);
    }
}
