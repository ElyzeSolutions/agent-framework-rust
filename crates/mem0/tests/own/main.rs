//! Tests of this version alone.
#![cfg(test)]

#[path = "../support/mod.rs"]
mod support;

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ContextProvider, Environment, Session, Settings, Values};
use agent_framework_mem0::{Mem0Client, MemoryScope};
use agent_framework_testkit::{FakeTransport, HttpReply, Logs};
use agent_framework_transport::{TransportError, TransportErrorKind};
use http::StatusCode;
use serde_json::json;

use support::{added, after, before, platform, self_hosted, turn};

fn person_and_agent() -> MemoryScope {
    MemoryScope::user("u").with_agent("a")
}

#[tokio::test]
async fn one_failed_search_does_not_hide_the_other_one() {
    let service = FakeTransport::new()
        .reply(HttpReply::Fail(TransportErrorKind::Connect))
        .reply(HttpReply::json(
            &json!({"results": [{"id": 7, "memory": "still here"}, 3, {"id": 8}, {"id": 7}]}),
        ));
    let provider = platform(&service)
        .store_for(person_and_agent())
        .search_for(person_and_agent());
    let turn = before(&provider, vec![Message::user("x")]).await.unwrap();
    let texts = added(&turn, "mem0");
    assert!(
        texts.len() == 1 && texts[0].ends_with(":\nstill here"),
        "{texts:?}"
    );
}

#[tokio::test]
async fn an_answer_in_another_form_is_no_memory() {
    for answer in [
        json!("text"),
        json!({"results": "text"}),
        json!({"error": 1}),
    ] {
        let logs = Logs::start();
        let service = FakeTransport::new().reply(HttpReply::json(&answer));
        let provider = platform(&service)
            .store_for(MemoryScope::user("u"))
            .search_for(MemoryScope::user("u"));
        let turn = before(&provider, vec![Message::user("x")]).await.unwrap();
        assert_eq!(turn.context(), []);
        assert_eq!(logs.warnings().len(), 1, "{answer}");
    }
}

/// The caller must know that Mem0 did not learn. The error has no text of the person.
#[tokio::test]
async fn failed_storage_is_an_error_without_private_data() {
    let status = StatusCode::BAD_REQUEST;
    let service = FakeTransport::new().reply(HttpReply::status(status, "bad: my secret"));
    let provider = platform(&service).store_for(MemoryScope::user("alice"));
    let result = after(&provider, vec![Message::user("my secret")], Vec::new()).await;
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(error.detail::<StatusCode>(), Some(&status));
    let shown = format!("{error} {error:?}");
    assert!(
        !shown.contains("secret") && !shown.contains("alice"),
        "{shown}"
    );
}

#[tokio::test]
async fn the_transport_error_stays_in_the_chain() {
    let service = FakeTransport::new().reply(HttpReply::Fail(TransportErrorKind::Refused));
    let provider = platform(&service).store_for(MemoryScope::user("u"));
    let result = after(&provider, vec![Message::user("x")], Vec::new()).await;
    let error = result.unwrap_err();
    let cause = error.downcast_ref::<TransportError>().unwrap();
    assert_eq!(cause.kind(), TransportErrorKind::Refused);
}

#[tokio::test]
async fn the_transport_gets_the_values_of_the_program() {
    #[derive(Clone, Debug, PartialEq)]
    struct Payer(&'static str);

    let service = FakeTransport::new().reply(HttpReply::json(&json!([])));
    let provider = platform(&service)
        .store_for(MemoryScope::user("u"))
        .search_for(MemoryScope::user("u"));
    let mut turn = turn(&Session::new(), vec![Message::user("x")]);
    turn.values = Values::new().with(Payer("budget"));
    provider.before_run(&mut turn).await.unwrap();
    let sent = service.sent();
    assert_eq!(sent[0].call.context.get::<Payer>(), Some(&Payer("budget")));
}

#[tokio::test]
async fn an_own_server_deletes_below_its_own_path() {
    let service = FakeTransport::new();
    let provider = self_hosted(&service).store_for(person_and_agent());
    provider.clear(&Session::new()).await.unwrap();
    assert_eq!(service.paths(), ["DELETE memories?agent_id=a&user_id=u"]);
}

#[test]
fn a_key_that_no_header_can_have_is_an_error() {
    for (key, kind) in [
        (" ", ErrorKind::SettingNotFound),
        ("a\nb", ErrorKind::InvalidValue),
    ] {
        let error = Mem0Client::platform(key).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(!format!("{error:?}").contains("a\\nb"));
    }
}

#[test]
fn the_key_can_come_from_the_environment() {
    let settings = |environment| Settings::new("MEM0_").with_environment(environment);
    let empty = settings(Environment::empty());
    let error = Mem0Client::from_settings(&empty).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
    assert!(error.to_string().contains("MEM0_API_KEY"), "{error}");

    let full = settings(Environment::empty().with("MEM0_API_KEY", "m0-secret"));
    let client = Mem0Client::from_settings(&full).unwrap();
    assert!(!format!("{client:?}").contains("m0-secret"));
}
