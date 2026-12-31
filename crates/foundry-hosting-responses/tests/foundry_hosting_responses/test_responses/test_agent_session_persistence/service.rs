//! A conversation that is at the service of the model.

use std::sync::{Arc, Mutex};

use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesRequest};
use agent_framework_testkit::FakeClient;
use serde_json::json;

use super::talk;
use crate::support::models::{
    THREAD, heard, kept, store_options, storing, storing_option, threads, with_options,
};
use crate::support::sessions::Sessions;
use crate::support::{Caller, host_of};

const SERVICE: HistorySource = HistorySource::InferenceService;
const CHILD: &str = "_foundry_service_child";

fn thread() -> String {
    THREAD.to_owned()
}

#[tokio::test]
async fn test_agent_server_history_clears_restored_service_session_id() {
    let client = storing();
    let (caller, sessions) = talk(&client, HistorySource::Host);
    let first = caller.say("first", false).await;
    let stale = sessions.get(&first.id()).unwrap();
    stale.set_service_id(Some("contaminated-service-thread".into()));
    sessions.put(&first.id(), &stale);
    let second = caller.follow("next", false, &first).await;
    second.complete();
    assert_eq!(store_options(&client), [Some(false), Some(false)]);
    assert_eq!(threads(&client), [None, None]);
    assert_eq!(sessions.get(&second.id()).unwrap().service_id(), None);
}

#[tokio::test]
async fn test_agent_history_preserves_service_storage() {
    for of_agent in [Some(true), None] {
        let client = storing();
        let options = of_agent.map_or_default(storing_option);
        let (host, sessions) = kept(with_options(&client, &options), HistorySource::Agent);
        let caller = Caller::local(host);
        let first = caller.say("first", false).await;
        let second = caller.follow("second", false, &first).await;
        second.complete();
        assert_eq!(heard(&client), [["first"], ["second"]]);
        assert_eq!(store_options(&client), [of_agent, of_agent]);
        assert_eq!(threads(&client), [None, Some(thread())]);
        let saved = sessions.get(&second.id()).unwrap();
        assert_eq!(saved.service_id(), Some(json!(THREAD)));
    }
}

#[tokio::test]
async fn test_service_history_preserves_private_continuation() {
    let client = storing();
    let agent = with_options(&client, &storing_option(false));
    let (host, sessions) = kept(agent, SERVICE);
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    second.complete();
    assert_eq!(heard(&client), [["first"], ["second"]]);
    assert_eq!(store_options(&client), [Some(true), Some(true)]);
    assert_eq!(threads(&client), [None, Some(thread())]);
    assert!(!second.body.contains(THREAD));
    let saved = sessions.get(&second.id()).unwrap();
    assert_eq!(saved.service_id(), Some(json!(THREAD)));
}

#[tokio::test]
async fn test_async_agent_factory_reuses_private_service_session_across_requests() {
    let clients: Arc<Mutex<Vec<FakeClient>>> = Arc::default();
    let made = Arc::clone(&clients);
    let source = AgentSource::from_factory(move |_: Arc<ResponsesRequest>| {
        let client = storing();
        made.lock().unwrap().push(client.clone());
        async move { Ok(with_options(&client, &storing_option(true))) }
    });
    let sessions = Sessions::default();
    let host = host_of(source)
        .history(SERVICE)
        .sessions(Arc::new(sessions.clone()));
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    second.complete();
    let clients = clients.lock().unwrap();
    assert_eq!(clients.len(), 2);
    assert_eq!(threads(&clients[0]), [None]);
    assert_eq!(threads(&clients[1]), [Some(thread())]);
    assert_eq!(store_options(&clients[1]), [Some(true)]);
    let saved = sessions.get(&second.id()).unwrap();
    assert_eq!(saved.service_id(), Some(json!(THREAD)));
}

#[tokio::test]
async fn test_service_history_rejects_second_child_of_provider_response() {
    let client = storing();
    let (caller, _) = talk(&client, SERVICE);
    let first = caller.say("first", false).await;
    caller.follow("second", false, &first).await.complete();
    let fork = caller.follow("fork", false, &first).await;
    fork.assert_wrong("cannot be forked");
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_service_history_rejects_store_false_continuation_as_a_caller_mistake() {
    for is_stream in [false, true] {
        let client = storing();
        let (caller, _) = talk(&client, SERVICE);
        let first = caller.say("first", false).await;
        let more = json!({"previous_response_id": first.id(), "store": false});
        let reply = caller.say_with("second", is_stream, more).await;
        reply.assert_wrong("store=false cannot resume service-managed history");
        assert_eq!(client.calls(), 1);
    }
}

#[tokio::test]
async fn test_invalid_approval_does_not_consume_service_parent() {
    let client = storing();
    let (caller, sessions) = talk(&client, SERVICE);
    let first = caller.say("first", false).await;
    let answer = json!({
        "type": "mcp_approval_response", "approval_request_id": "unknown-approval", "approve": true,
    });
    let body = json!({"input": [answer], "store": true, "previous_response_id": first.id()});
    caller.send(body).await.assert_failed("unknown-approval");
    assert_eq!(sessions.state(&first.id(), CHILD), None);
    assert_eq!(client.calls(), 1);
    caller.follow("corrected", false, &first).await.complete();
    assert_eq!(heard(&client), [["first"], ["corrected"]]);
    let fork = caller.follow("another child", false, &first).await;
    fork.assert_wrong("cannot be forked");
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_store_false_agent_continuation_fails_instead_of_using_service_history() {
    let client = storing();
    let agent = with_options(&client, &storing_option(true));
    let (host, _) = kept(agent, HistorySource::Agent);
    let caller = Caller::local(host);
    let first = caller.say("Hello", false).await;
    let more = json!({"previous_response_id": first.id(), "store": false});
    let reply = caller.say_with("cannot resume", false, more).await;
    reply.assert_failed("store=false cannot continue agent-managed downstream service history");
    assert_eq!(client.calls(), 1);
}
