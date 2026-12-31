//! Tests that the Python version does not have.
#![cfg(test)]
#![expect(dead_code, reason = "the service has more than these tests need")]

#[path = "../common/service.rs"]
mod service;

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatOptions, Environment};
use agent_framework_foundry_local::FoundryLocalClient;
use agent_framework_testkit::FakeTransport;
use serde_json::{Value, json};

use service::{FakeService, URL, build, exchange, hello, lazy, of, refused, run, send};

fn extra(value: Value) -> ChatOptions {
    let Value::Object(extra) = value else {
        panic!("an object")
    };
    ChatOptions {
        extra: JsonMap::from_iter(extra),
        ..ChatOptions::default()
    }
}

/// The service has the new name of no field, also when the program wrote it itself.
#[test]
fn an_open_field_with_the_new_name_goes_out_with_the_old_one() {
    let options = extra(json!({"extra_body": {"max_completion_tokens": 7, "top_k": 3}}));
    let (answer, bodies) = exchange(&options, false);
    answer.unwrap();
    assert_eq!(bodies[0]["max_tokens"], 7);
    assert_eq!(bodies[0]["top_k"], 3);
    let fields = bodies[0].as_object().unwrap();
    assert!(!fields.contains_key("max_completion_tokens"));
    assert!(!fields.contains_key("metadata"));
}

/// Dropping the client while it is made must not leave the next one without a service, and the work is not done twice.
#[test]
fn a_client_that_nobody_waits_for_does_not_block_the_next_one() {
    run(async {
        let service = FakeService::stopped(Some(&[URL]));
        let gate = service.public.hold();
        let first = tokio::spawn(of(&service).build());
        gate.entered.notified().await;
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let second = tokio::spawn(of(&service).prepare_on_request().build());
        gate.open.notify_one();
        second.await.unwrap().unwrap();
        assert_eq!((service.did("start"), service.did("stop")), (1, 0));
        assert_eq!(service.public.counts(), (1, 1));
    });
}

/// A model that is loaded answers also while another client loads another model for minutes.
#[test]
fn a_loaded_model_does_not_wait_for_another_one() {
    run(async {
        let (ready, busy) = (FakeService::running(), FakeService::running());
        let server = FakeTransport::new().otherwise(hello(false));
        let client = lazy(&ready, &server).await;
        ready.public.set_loaded();
        let gate = busy.public.hold();
        let loading = tokio::spawn(of(&busy).build());
        gate.entered.notified().await;
        let answer = send(&client, ChatOptions::default(), false).await;
        assert_eq!(answer.unwrap().text(), "Hello");
        assert!(!loading.is_finished());
        gate.open.notify_one();
        loading.await.unwrap().unwrap();
    });
}

#[test]
fn without_a_service_the_client_says_what_is_missing() {
    let builder = FoundryLocalClient::builder().model("phi");
    let text = refused(builder.environment(Environment::empty()));
    assert!(text.contains("give a service"));
}

#[test]
fn debug_shows_no_program_and_no_key() {
    let client = build(of(&FakeService::running())).unwrap();
    let shown = format!("{client:?}");
    assert!(shown.contains("test-model-id") && !shown.contains("foundry-local"));
    let service = FakeService::running();
    let shown = format!("{:?}", of(&service).download_cancel(Arc::default()));
    assert!(shown.starts_with("FoundryLocalClientBuilder"));
}
