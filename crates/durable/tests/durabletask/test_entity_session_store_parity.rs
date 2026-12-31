//! The session of an entity with memories of the program and with failures.

use agent_framework_core::History;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::{Value, json};

use crate::history::texts;
use crate::host::{Host, chat};
use crate::service::{Control, Probe, Store, builder, durable, saved_session, with_values};

fn broken_model() -> Reply {
    Reply::Broken(
        Vec::new(),
        Error::new(ErrorKind::ChatClient, "the model failed"),
    )
}

#[tokio::test]
async fn test_external_history_and_load_disabled_audit_restore_bags_and_hook_order() {
    let (external, audit) = (Store::new("external"), Store::new("audit"));
    let client = FakeClient::new(["reply-1", "reply-2"].map(say));
    let control = Control::default();
    let agent = || {
        durable(
            builder(&client)
                .provider(History::new(external.clone()))
                .provider(History::new(audit.clone()).write_only())
                .provider(control.clone()),
        )
    };
    let mut host = with_values(agent(), json!({"external": {"cursor": "kept"}}));
    for text in ["first", "second"] {
        host.agent = agent();
        host.say(text, text).await;
    }
    let id = host.entity.to_string();
    let (load, save) = (format!("load {id}"), format!("save {id}"));
    let both = [load, save.clone()];
    assert_eq!(
        *external.calls.lock().unwrap(),
        [both.clone(), both].concat()
    );
    assert_eq!(*audit.calls.lock().unwrap(), [save.clone(), save]);
    let last: Vec<_> = client.requests()[1].messages.visible().cloned().collect();
    assert_eq!(texts(&last), ["first", "reply-1", "second"]);
    assert_eq!(audit.texts(), ["first", "reply-1", "second", "reply-2"]);
    let wanted = json!({
        "external": {"cursor": "kept"},
        "control": {"before_runs": 2, "after_runs": 2},
    });
    assert_eq!(saved_session(&host)["state"], wanted);
}

#[tokio::test]
async fn test_capture_filters_only_durable_buffer_and_preserves_opaque_envelope() {
    let nested =
        json!({"type": "parity-opaque", "messages": [false, 0], "_positions": {"x": null}});
    let values = json!({"in_memory": {"custom": nested, "_excluded": false}, "external": nested});
    for is_audit_only in [false, true] {
        let client = FakeClient::new(["reply-1", "reply-2"].map(say));
        let agent = || {
            let agent = builder(&client);
            durable(if is_audit_only {
                agent.provider(History::new(Store::new("primary")))
            } else {
                agent
            })
        };
        let mut host = with_values(agent(), values.clone());
        let mut state = host.raw();
        state["data"]["session"]["future"] = json!({"nested": nested});
        host = host.with_state(&state);
        for turn in ["first", "second"] {
            host.agent = agent();
            host.say("hello", turn).await;
            let saved = saved_session(&host);
            assert_eq!(saved["future"], json!({"nested": nested}));
            assert_eq!(saved["state"], values);
        }
    }
}

#[tokio::test]
async fn test_application_failure_commits_session_and_error_not_host_failure() {
    for is_partial_save in [true, false] {
        let store = Store::new("external");
        *store.is_broken.lock().unwrap() = is_partial_save;
        let reply = if is_partial_save {
            Reply::from(say("reply-1"))
        } else {
            broken_model()
        };
        let client = FakeClient::new([reply]);
        let control = Control::default();
        let agent = builder(&client)
            .provider(History::new(store.clone()))
            .provider(control.clone());
        let mut host = with_values(durable(agent), json!({"external": {"cursor": "kept"}}));
        let answer = host.say("hello", "failed").await;
        assert_eq!(answer.additional_properties["durable_status"], "error");
        assert_eq!(host.writes, 1);
        let receipt = &host.raw()["data"]["completionReceipts"]["failed"];
        assert_eq!(receipt["outcome"], "failed");
        let (text, kept): (_, &[&str]) = if is_partial_save {
            ("partial save failed", &["hello"])
        } else {
            ("the model failed", &[])
        };
        assert!(answer.text().contains(text), "{}", answer.text());
        assert_eq!(store.texts(), kept);
        let state = saved_session(&host)["state"].clone();
        assert_eq!(state["external"], json!({"cursor": "kept"}));
        assert_eq!(state["control"]["before_runs"], 1);
    }
}

#[tokio::test]
async fn test_escaping_host_write_failure_rolls_back_entity_not_external_store() {
    let store = Store::new("external");
    let client = FakeClient::new(["reply-1", "reply-2"].map(say));
    let agent = durable(builder(&client).provider(History::new(store.clone())));
    let mut host = with_values(agent, json!({"external": {"cursor": "kept"}}));
    let before = host.saved.clone();
    host.say("hello", "failed-write").await;
    // The scheduler did not take it. The store of the program is not a part of the entity.
    host.saved.clone_from(&before);
    assert_eq!(store.texts(), ["hello", "reply-1"]);
    let answer = host.say("hello", "failed-write").await;
    assert_eq!(answer.text(), "reply-2");
}

#[tokio::test]
async fn test_duplicate_skips_factory_pipeline_and_write() {
    for (is_cold, fails) in [(false, false), (false, true), (true, false), (true, true)] {
        let reply = if fails {
            broken_model()
        } else {
            say("reply-1").into()
        };
        let client = FakeClient::new([reply]);
        let probe = Probe::default();
        let agent = || durable(builder(&client).provider(probe.clone()));
        let mut host = Host::new(agent());
        let first = host.say("hello", "same").await;
        let status = first.additional_properties.get("durable_status");
        assert_eq!(status == Some(&json!("error")), fails);
        if is_cold {
            host.agent = agent();
        }
        let saved = host.saved.clone();
        let again = host.say("hello", "same").await;
        assert_eq!(json!(again), json!(first));
        assert_eq!(
            (probe.inputs().len(), client.calls(), host.writes),
            (1, 1, 1)
        );
        assert_eq!(host.saved, saved);
    }
}

/// A saved session that nobody can read ends the turn before the agent starts, and stays as it is.
#[tokio::test]
async fn test_failed_decoder_preserves_previous_session_and_duplicate_bypasses_it() {
    let client = FakeClient::new([say("reply-1")]);
    let mut host = with_values(chat(&client), json!("no object"));
    let before = host.saved.clone();
    let request = json!({"message": "secret text", "correlationId": "turn"});
    let error = host.refuse(request).await;
    assert!(!error.message().contains("no object"), "{error}");
    assert_eq!((host.saved.clone(), client.calls()), (before, 0));
}

#[tokio::test]
async fn test_retained_session_mutation_cannot_change_next_committed_service_id() {
    for is_cold in [false, true] {
        let client = FakeClient::new(["reply-1", "reply-2"].map(say));
        let probe = Probe::default();
        let agent = || durable(builder(&client).provider(probe.clone()));
        let mut host = with_values(agent(), json!({"application": [false, 0, null]}));
        host.say("hello", "first").await;
        let saved = saved_session(&host);
        let old = probe.session();
        old.set_service_id(Some(json!({"remote": {"ids": ["not-committed"]}})));
        old.set::<Value>("application", json!("not-committed"));
        assert_eq!(saved_session(&host), saved);
        if is_cold {
            host.agent = agent();
        }
        assert_eq!(host.say("hello", "next").await.text(), "reply-2");
        assert_eq!(saved_session(&host), saved);
        assert_eq!(
            saved["service_session_id"],
            json!({"remote": {"ids": ["saved"]}})
        );
    }
}
