//! A reset removes only the conversation that the entity itself has.

use agent_framework_agent::SessionHistory;
use agent_framework_core::History;
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::history::texts;
use crate::host::{Host, Plain};
use crate::service::{Store, builder, durable, kept, request, storing, taken};

/// All memories of an agent, with the main one first or last.
fn agent(client: &FakeClient, main: History, audits: &[Store], is_main_first: bool) -> Host {
    let audits = audits
        .iter()
        .map(|audit| History::new(audit.clone()).write_only());
    let mut all: Vec<History> = audits.collect();
    let place = if is_main_first { 0 } else { all.len() };
    all.insert(place, main);
    let mut agent = builder(client);
    for history in all {
        agent = agent.provider(history);
    }
    Host::of(durable(agent), "thread")
}

fn old_messages() -> Vec<Message> {
    vec![
        Message::user("prior question"),
        Message::assistant("prior answer"),
    ]
}

async fn check_refused(host: &mut Host) {
    let before = (host.saved.clone(), host.writes);
    let error = host.call("reset", None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("external"), "{error}");
    assert_eq!((host.saved.clone(), host.writes), before);
}

fn last_request(client: &FakeClient) -> Vec<String> {
    let requests = client.requests();
    let messages: Vec<_> = requests
        .last()
        .unwrap()
        .messages
        .visible()
        .cloned()
        .collect();
    texts(&messages)
}

#[tokio::test]
async fn test_external_primary_reset_rejects_before_mutation_and_next_turn_keeps_context() {
    for audit_count in 0..3 {
        for is_main_first in [true, false] {
            let main = Store::new("external");
            *main.saved.lock().unwrap() = old_messages();
            let audits = [Store::new("audit-1"), Store::new("audit-2")];
            let audits = &audits[..audit_count];
            let client = FakeClient::new([say("reply-1")]);
            let mut host = agent(&client, History::new(main.clone()), audits, is_main_first);
            check_refused(&mut host).await;
            assert_eq!(main.calls.lock().unwrap().len(), 0);
            assert_eq!(host.say("next question", "next").await.text(), "reply-1");
            assert_eq!(
                last_request(&client),
                ["prior question", "prior answer", "next question"]
            );
            let all = ["prior question", "prior answer", "next question", "reply-1"];
            assert_eq!(main.texts(), all);
            for audit in audits {
                assert_eq!(audit.texts(), all[2..]);
            }
        }
    }
}

#[tokio::test]
async fn test_successful_external_turn_with_writing_audit_still_rejects_reset() {
    let (main, audit) = (Store::new("external"), Store::new("audit"));
    let client = FakeClient::new(["reply-1", "reply-2"].map(say));
    let mut host = agent(&client, History::new(main), &[audit], true);
    let first = host.say("question", "first").await;
    check_refused(&mut host).await;
    let again = host.say("must not execute", "first").await;
    assert_eq!(json!(again), json!(first));
    host.say("after rejection", "next").await;
    assert_eq!(
        last_request(&client),
        ["question", "reply-1", "after rejection"]
    );
}

/// The answers and the notes about messages stay, so nothing of before runs again.
async fn check_local_reset(mut host: Host, last: impl Fn() -> Vec<String>) {
    let first = host.run(request("prior", &["old"])).await;
    let mut wanted = host.raw();
    wanted["data"]["conversationHistory"] = json!([]);
    wanted["data"].as_object_mut().unwrap().remove("session");
    host.reset().await;
    assert_eq!(host.raw(), wanted);
    let again = host.say("must not execute", "prior").await;
    assert_eq!(json!(again), json!(first));
    assert_eq!(host.raw(), wanted);
    let answer = host.run(request("next", &["old", "new"])).await;
    assert_eq!(answer.text(), "reply-2");
    assert_eq!(last(), ["new"]);
    let talk: Vec<_> = host.talk().into_iter().map(|(_, text)| text).collect();
    assert_eq!(talk, ["new", "reply-2"]);
    assert_eq!(taken(&host), ["occ-new", "occ-old"]);
    let data: &Value = &host.raw()["data"];
    assert_eq!(
        data["completionReceipts"]["prior"],
        wanted["data"]["completionReceipts"]["prior"]
    );
}

#[tokio::test]
async fn test_local_reset_clears_only_history_and_session_preserving_delivery_and_ingestion() {
    let client = FakeClient::new(["reply-1", "reply-2"].map(say));
    let host = Host::of(durable(builder(&client)), "thread");
    check_local_reset(host, || last_request(&client)).await;
    // An agent without a memory gets the conversation from the entity.
    let answers = ["reply-1", "reply-2"].map(|text| Ok(crate::history::answer(text)));
    let agent = Plain::new(answers);
    let host = Host::of(agent.durable(), "thread");
    check_local_reset(host, || texts(&agent.last_input())).await;
}

#[tokio::test]
async fn test_store_only_audits_do_not_make_local_primary_reset_external() {
    for audit_count in [1, 2] {
        for is_main_first in [true, false] {
            let audits = [Store::new("audit-1"), Store::new("audit-2")];
            let audits = &audits[..audit_count];
            let client = FakeClient::new(["reply-1", "reply-2"].map(say));
            let main = History::new(SessionHistory::new());
            let host = agent(&client, main, audits, is_main_first);
            check_local_reset(host, || last_request(&client)).await;
            for audit in audits {
                assert_eq!(audit.texts(), ["old", "reply-1", "new", "reply-2"]);
            }
        }
    }
}

#[tokio::test]
async fn test_service_owned_external_run_keeps_primary_hooks_silent_but_reset_still_rejects() {
    for is_main_first in [true, false] {
        let main = Store::new("external");
        let client = storing(FakeClient::new([kept("reply-1", "S1")]));
        let audits = [Store::new("audit")];
        let mut host = agent(&client, History::new(main.clone()), &audits, is_main_first);
        host.say("service question", "service-owned").await;
        assert_eq!(last_request(&client), ["service question"]);
        assert_eq!(main.calls.lock().unwrap().len(), 0);
        assert_eq!(host.talk().len(), 0);
        check_refused(&mut host).await;
    }
}
