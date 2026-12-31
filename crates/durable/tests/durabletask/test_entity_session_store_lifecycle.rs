//! The session of an entity over good, failed and repeated turns.

use agent_framework_core::History;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::json;

use crate::host::{Host, Plain, chat};
use crate::service::{Control, Store, builder, durable, saved_session, with_values};

#[tokio::test]
async fn test_run_routes_through_store_and_duplicate_bypasses_it() {
    for is_external in [false, true] {
        let client = FakeClient::new([say("reply-1")]);
        let (control, store) = (Control::default(), Store::new("external"));
        let mut agent = builder(&client).provider(control.clone());
        if is_external {
            agent = agent.provider(History::new(store.clone()));
        }
        let counts = json!({"before_runs": 4, "after_runs": 3});
        let mut host = with_values(durable(agent), json!({"control": counts}));
        let first = host.say("hello", "same").await;
        assert_eq!(first.text(), "reply-1");
        assert_eq!(control.loaded(), [counts]);
        let counts = json!({"before_runs": 5, "after_runs": 4});
        assert_eq!(saved_session(&host)["state"]["control"], counts);
        assert_eq!(
            store.calls.lock().unwrap().len(),
            usize::from(is_external) * 2
        );
        let saved = host.saved.clone();
        let again = host.say("must not execute", "same").await;
        assert_eq!(json!(again), json!(first));
        assert_eq!(
            (control.loaded().len(), client.calls(), host.writes),
            (1, 1, 1)
        );
        assert_eq!(host.saved, saved);
    }
}

#[tokio::test]
async fn test_reused_entity_rebinds_after_success_application_failure_and_host_retry() {
    let failure = Error::new(ErrorKind::ChatClient, "the model failed");
    let client = FakeClient::new([
        Reply::from(say("reply-1")),
        Reply::Broken(Vec::new(), failure),
        Reply::from(say("reply-3")),
        Reply::from(say("reply-4")),
    ]);
    let control = Control::default();
    let agent = durable(builder(&client).provider(control.clone()));
    let counts = json!({"before_runs": 0, "after_runs": 0});
    let mut host = with_values(agent, json!({"control": counts}));
    let phases = [
        ("ok", "reply-1", true),
        ("error", "", true),
        ("retry", "reply-3", false),
        ("retry", "reply-4", true),
    ];
    for (turn, text, is_saved) in phases {
        let before = saved_session(&host)["state"]["control"].clone();
        let saved = host.saved.clone();
        let answer = host.say("hello", turn).await;
        assert_eq!(control.loaded().last(), Some(&before));
        if text.is_empty() {
            assert!(answer.text().contains("the model failed"));
            let again = host.say("must not execute", turn).await;
            assert_eq!(json!(again), json!(answer));
        } else {
            assert_eq!(answer.text(), text);
        }
        if !is_saved {
            // The scheduler did not take the turn.
            host.saved = saved;
        }
    }
    assert_eq!((control.loaded().len(), client.calls()), (4, 4));
    let counts = json!({"before_runs": 3, "after_runs": 2});
    assert_eq!(saved_session(&host)["state"]["control"], counts);
}

#[tokio::test]
async fn test_agent_without_context_pipeline_does_not_use_store() {
    let agent = Plain::say("reply-1");
    let mut host = Host::new(agent.durable());
    assert_eq!(host.say("hello", "plain").await.text(), "reply-1");
    assert_eq!(host.state().session(), None);
    assert_eq!((agent.requests.lock().unwrap().len(), host.writes), (1, 1));
}

#[tokio::test]
async fn test_reset_is_synchronous_and_preserves_control_state_without_store_calls() {
    let client = FakeClient::new([say("reply-1")]);
    let mut host = Host::new(chat(&client));
    host.say("hello", "first").await;
    let mut wanted = host.raw();
    wanted["data"]["conversationHistory"] = json!([]);
    wanted["data"].as_object_mut().unwrap().remove("session");
    host.reset().await;
    assert_eq!(host.raw(), wanted);
    assert_eq!((client.calls(), host.writes), (1, 2));
    let data = &host.raw()["data"];
    assert_eq!(data["completionReceipts"]["first"]["outcome"], "succeeded");
}
