//! The session of the framework over several turns, with a restart between each two of them.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, ClientInfo, ContextProvider, FinishedTurn, History, Session,
};
use agent_framework_durable::DurableAgent;
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::{Value, json};

use crate::host::{Host, Plain, chat};
use crate::service::{
    Probe, Store, builder, codes, durable, host, kept, request, saved_session, storing, taken,
};

/// Adds the text of the input to a list in the session.
struct Turns;

impl ContextProvider for Turns {
    fn id(&self) -> &'static str {
        "turns"
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let text = turn.input[0].text();
        let added = turn
            .session
            .update::<Vec<String>, _>("turns", |turns| turns.push(text));
        Box::pin(std::future::ready(added))
    }
}

fn with_store(turn: &str, text: &str, stores: bool) -> Value {
    json!({"message": text, "correlationId": turn, "options": {"store": stores}})
}

#[tokio::test]
async fn test_cold_restart_restores_same_session_id_to_provider_hooks() {
    let client = FakeClient::new(["answer-1", "answer-2"].map(say));
    let probe = Probe::default();
    let agent = || durable(builder(&client).provider(probe.clone()));
    let mut host = Host::of(agent(), "same-thread");
    host.say("hello", "first").await;
    host.agent = agent();
    assert_eq!(host.say("again", "second").await.text(), "answer-2");
    let sessions = probe.sessions.lock().unwrap();
    let ids: Vec<_> = sessions.iter().map(Session::id).collect();
    assert_eq!(ids, ["@dafx-review@same-thread"; 2]);
}

#[tokio::test]
async fn test_cold_restart_exposes_restored_session_to_provider_before_hook() {
    let client = FakeClient::new(["one", "two"].map(say));
    let probe = Probe::default();
    let agent = || durable(builder(&client).provider(probe.clone()).provider(Turns));
    let mut host = Host::of(agent(), "restore");
    host.say("alpha", "first").await;
    host.agent = agent();
    assert_eq!(saved_session(&host)["state"]["turns"], json!(["alpha"]));
    host.say("beta", "second").await;
    let turns: Option<Vec<String>> = probe.session().get("turns").unwrap();
    assert_eq!(turns.unwrap(), ["alpha", "beta"]);
}

#[tokio::test]
async fn test_public_entity_qualified_id_isolated_for_same_thread_two_agents() {
    for name in ["Alpha", "Beta"] {
        let agent = DurableAgent::named(name, Arc::new(Plain::say("x"))).unwrap();
        let mut host = Host::of(agent, "shared");
        host.say("first", "turn").await;
        let id = format!("@dafx-{}@shared", name.to_lowercase());
        assert_eq!(host.entity.to_string().to_lowercase(), id);
        assert_eq!(saved_session(&host)["session_id"], host.entity.to_string());
    }
}

#[tokio::test]
async fn test_custom_provider_stored_state_restores_typed_message_state_via_registry() {
    // A value in the session is JSON here, and each reader says its type.
    let client = FakeClient::new(["one", "two"].map(say));
    let agent = || durable(builder(&client).provider(Turns));
    let mut host = Host::of(agent(), "typed");
    for text in ["one", "two"] {
        host.agent = agent();
        host.say(text, text).await;
    }
    let session: Session = serde_json::from_value(saved_session(&host)).unwrap();
    let turns: Option<Vec<String>> = session.get("turns").unwrap();
    assert_eq!(turns.unwrap(), ["one", "two"]);
}

#[tokio::test]
async fn test_service_true_false_true_external_primary_and_store_only_audit_do_not_duplicate_load()
{
    for stores_by_default in [true, false] {
        let external = Store::new("external");
        let audit = Store::new("audit");
        let client = FakeClient::new([
            kept("reply-1", "service-thread-1"),
            say("reply-2"),
            kept("reply-3", "service-thread-2"),
        ]);
        let client = client.with_info(ClientInfo {
            stores_by_default,
            ..ClientInfo::default()
        });
        let agent = || {
            let audit = History::new(audit.clone()).write_only();
            durable(
                builder(&client)
                    .provider(History::new(external.clone()))
                    .provider(audit),
            )
        };
        let mut host = Host::of(agent(), "shared");
        for (number, stores) in [(1, true), (2, false), (3, true)] {
            host.agent = agent();
            let turn = with_store(&format!("corr-{number}"), &format!("turn-{number}"), stores);
            let answer = host.run(turn).await;
            assert_eq!(answer.text(), format!("reply-{number}"));
        }
        let id = host.entity.to_string();
        assert_eq!(
            *external.calls.lock().unwrap(),
            [format!("load {id}"), format!("save {id}")]
        );
        assert_eq!(external.texts(), ["turn-2", "reply-2"]);
        let all = [
            "turn-1", "reply-1", "turn-2", "reply-2", "turn-3", "reply-3",
        ];
        assert_eq!(audit.texts(), all);
        assert_eq!(
            saved_session(&host)["service_session_id"],
            "service-thread-2"
        );
    }
}

#[tokio::test]
async fn test_store_false_ignores_inactive_conversation_id_but_restores_original_service_id_after_run()
 {
    let client = FakeClient::new([say("reply")]);
    let mut host = host(durable(builder(&client)));
    host.run(with_store("turn-1", "hello", false)).await;
    assert_eq!(client.requests()[0].options.conversation_id, None);
    let saved = saved_session(&host);
    assert_eq!(saved["service_session_id"], "S0");
    assert_eq!(saved["state"], json!({"untouched": {"marker": [false, 0]}}));
}

#[tokio::test]
async fn test_unknown_session_siblings_preserved_through_cold_restart_and_next_commit() {
    let client = FakeClient::new(["one", "two"].map(say));
    let mut state = crate::state::empty("2.0.0");
    let mut session = crate::service::session(json!("saved"));
    session["name"] = "original".into();
    session["default"] = json!({"audit": true});
    state["data"]["session"] = session;
    let mut host = Host::of(chat(&client), "thread").with_state(&state);
    for turn in ["turn-1", "turn-2"] {
        host.agent = chat(&client);
        host.run(with_store(turn, "hello", false)).await;
    }
    let saved = saved_session(&host);
    assert_eq!(saved["name"], "original");
    assert_eq!(saved["default"], json!({"audit": true}));
    assert_eq!(saved["state"], json!({"untouched": {"marker": [false, 0]}}));
}

#[tokio::test]
async fn test_partial_acceptance_records_ingestion_for_unsaved_inputs_only_when_later_failure_occurs()
 {
    // A store of the program cannot say which part it kept. So the caller can send both messages again, and none is lost.
    let store = Store::new("external");
    *store.is_broken.lock().unwrap() = true;
    let probe = Probe::default();
    let client = FakeClient::new(["one", "two"].map(say));
    let agent = builder(&client)
        .provider(probe.clone())
        .provider(History::new(store.clone()));
    let mut host = Host::of(durable(agent), "thread");
    let answer = host
        .run(request("corr-1", &["accepted", "unaccepted"]))
        .await;
    assert!(
        answer.text().contains("partial save failed"),
        "{}",
        answer.text()
    );
    assert_eq!(codes(&answer), ["Storage"]);
    assert_eq!(taken(&host).len(), 0);
    let receipt = &host.raw()["data"]["completionReceipts"]["corr-1"];
    assert_eq!(receipt["outcome"], "failed");

    *store.is_broken.lock().unwrap() = false;
    let answer = host
        .run(request("corr-2", &["accepted", "unaccepted"]))
        .await;
    assert_eq!(answer.text(), "two");
    assert_eq!(probe.inputs()[1], ["accepted", "unaccepted"]);
    assert_eq!(taken(&host), ["occ-accepted", "occ-unaccepted"]);
}

#[tokio::test]
async fn test_service_owned_turn_restores_new_service_id_after_cold_restart() {
    let client = storing(FakeClient::new([
        kept("one", "service-1"),
        kept("two", "service-2"),
    ]));
    let audit = Store::new("audit");
    let agent = || durable(builder(&client).provider(History::new(audit.clone()).write_only()));
    let mut host = Host::of(agent(), "service");
    host.say("hello", "corr-1").await;
    host.agent = agent();
    host.say("again", "corr-2").await;
    let sent = client.requests()[1].options.conversation_id.clone();
    assert_eq!(sent.as_deref(), Some("service-1"));
    assert_eq!(saved_session(&host)["service_session_id"], "service-2");
    // The service has the messages, so the state has none.
    assert_eq!(host.talk().len(), 0);
}

#[tokio::test]
async fn test_accepted_result_cold_restart_does_not_reexecute_same_correlation() {
    let client = FakeClient::new([Reply::from(say("reply"))]);
    let mut host = Host::new(chat(&client));
    let first = host.say("hello", "same").await;
    host.agent = chat(&client);
    let again = host.say("hello", "same").await;
    assert_eq!(json!(again), json!(first));
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_store_only_audit_receives_messages_once_per_turn_after_cold_restarts() {
    let audit = Store::new("audit");
    let client = FakeClient::new(["answer-1", "answer-2"].map(say));
    let agent = || durable(builder(&client).provider(History::new(audit.clone()).write_only()));
    let mut host = Host::of(agent(), "audit-session");
    host.say("one", "corr-1").await;
    host.agent = agent();
    host.say("two", "corr-2").await;
    assert_eq!(audit.texts(), ["one", "answer-1", "two", "answer-2"]);
}

#[tokio::test]
async fn test_cold_retry_reexecutes_only_unsaved_turn_after_commit_failure() {
    let client = FakeClient::new(["reply-1", "reply-2", "reply-3"].map(say));
    let mut host = Host::new(chat(&client));
    host.say("first question", "corr-0").await;
    let saved = host.saved.clone();
    host.say("question", "corr-1").await;
    // The scheduler did not take the second turn.
    host.saved = saved;
    host.agent = chat(&client);
    let answer = host.say("question", "corr-1").await;
    assert_eq!(answer.text(), "reply-3");
    let again = host.say("question", "corr-1").await;
    assert_eq!(json!(again), json!(answer));
    let first = host.say("first question", "corr-0").await;
    assert_eq!(first.text(), "reply-1");
    assert_eq!(client.calls(), 3);
}
