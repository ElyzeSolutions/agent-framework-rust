//! The middleware that a processor makes, with a service that cannot answer.

use std::sync::Arc;

use agent_framework_core::types::{Error, Message};
use agent_framework_core::{
    AgentContext, AgentInfo, ChatContext, ChatOptions, ChatRequest, Halt, RunRequest, Session,
    Stage,
};
use agent_framework_purview::{
    MemoryCache, PurviewCache as _, PurviewClient, PurviewFailure, PurviewProcessor,
    PurviewSettings,
};
use agent_framework_testkit::FakeTransport;
use agent_framework_transport::token_from;
use serde_json::json;

use crate::support::play::{Passed, pass};
use crate::support::{TENANT, USER, application, credential};

const NO_BILLING: &str = "Billing is not enabled for this tenant.";

fn message() -> Message {
    Message::user("Synthetic prompt").with_property("userId", USER)
}

fn call() -> ChatContext {
    ChatContext::new(ChatRequest::new(vec![message()], ChatOptions::default()))
}

/// A tenant that is known to have no billing.
async fn unlicensed() -> (PurviewProcessor, FakeTransport) {
    let mut settings = PurviewSettings::new("TestApp");
    settings.tenant_id = Some(TENANT.to_owned());
    let cache = MemoryCache::new(10_000);
    let key = format!("purview:payment_required:{TENANT}");
    let time = settings.cache_time;
    cache.set(&key, json!(NO_BILLING), time).await.unwrap();
    let service = FakeTransport::new();
    let credential = credential(&application());
    let client = PurviewClient::with_transport(service.clone(), credential, &settings);
    let processor = PurviewProcessor::new(client, settings).with_cache(cache);
    (processor, service)
}

#[track_caller]
fn failure<C: Stage<Halt = Halt>>(passed: Passed<C>) -> Error {
    assert!(!passed.is_called, "the model must not start");
    match passed.end {
        Err(Halt::Fail(error)) => error,
        _ => panic!("the run must fail"),
    }
}

#[track_caller]
fn assert_no_billing(error: &Error) {
    assert_eq!(error.message(), NO_BILLING);
    let failure = PurviewFailure::of(error);
    assert_eq!(failure, Some(PurviewFailure::PaymentRequired));
}

#[tokio::test]
async fn chat_composition_observes_tenant_billing_state_before_calling_model_async() {
    let (processor, service) = unlicensed().await;
    let chain = vec![Arc::new(processor.chat_middleware()) as _];
    assert_no_billing(&failure(pass(chain, call(), |_| ()).await));
    assert_eq!(service.paths(), Vec::<String>::new());
}

#[tokio::test]
async fn agent_composition_observes_tenant_billing_state_before_calling_model_async() {
    let (processor, service) = unlicensed().await;
    let mut request = RunRequest::new(message());
    let saved = serde_json::to_string(&Session::new()).unwrap();
    request.session = Some(serde_json::from_str(&saved).unwrap());
    let context = AgentContext::new(AgentInfo::default(), request);
    let chain = vec![Arc::new(processor.agent_middleware()) as _];
    let passed = pass(chain, context, |_| ()).await;
    assert!(passed.context.reply.is_none(), "no update can come");
    assert_no_billing(&failure(passed));
    assert_eq!(service.paths(), Vec::<String>::new());
}

#[tokio::test]
async fn chat_middleware_without_custom_cache_respects_fail_closed_configuration_async() {
    let refused = token_from(|| async { Err("Credential unavailable.".into()) });
    let settings = PurviewSettings::new("TestApp");
    let service = FakeTransport::new();
    let client = PurviewClient::with_transport(service.clone(), refused, &settings);
    let processor = PurviewProcessor::new(client, settings);
    let chain = vec![Arc::new(processor.chat_middleware()) as _];
    let error = failure(pass(chain, call(), |_| ()).await);
    let kind = PurviewFailure::of(&error);
    assert_eq!(kind, Some(PurviewFailure::Authentication));
    let source = std::error::Error::source(&error).unwrap();
    assert_eq!(source.to_string(), "Credential unavailable.");
    assert_eq!(service.paths(), Vec::<String>::new());
}
