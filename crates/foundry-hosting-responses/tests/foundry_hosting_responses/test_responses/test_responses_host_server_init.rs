//! Which agents and settings a host takes.

use std::sync::Arc;

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{Agent, AgentSetup, ChatOptions, History, HistorySetup, Session};
use agent_framework_foundry_hosting::{AgentSource, FoundryServer};
use agent_framework_foundry_hosting_responses::{
    BackgroundSource, HistorySource, ResponsesHost, ResponsesRequest,
};
use agent_framework_testkit::{ActingAgent, text_updates};
use serde_json::json;

use crate::support::flows::Notes;
use crate::support::graphs::as_agent;
use crate::support::models::{
    chat, extra, recording, shared, storing, storing_option, with_options,
};
use crate::support::sessions::Sessions;
use crate::support::{Caller, agent, host, host_of, local, says, source, stream, text};

const UNKNOWN: &str = "caresp_00000000000000000000000000000000000000000000000000";
const SECRET: &str = "session-storage-secret at C:\\sensitive\\session_store.py";

/// The error of a server with this host.
fn refusal(host: ResponsesHost) -> String {
    let server = FoundryServer::from(local()).with(host);
    server.err().unwrap().message().to_owned()
}

fn assert_refused(host: ResponsesHost, text: &str) {
    let refusal = refusal(host);
    assert!(refusal.contains(text), "{refusal}");
}

fn assert_accepted(host: ResponsesHost) {
    assert!(FoundryServer::from(local()).with(host).is_ok());
}

/// An agent of somebody else that says nothing about its setup.
fn custom() -> ActingAgent {
    ActingAgent::streaming(&["ok"])
}

#[test]
fn test_init_basic() {
    assert_accepted(host(&says("hi")));
}

#[test]
fn test_init_uses_default_store_providers() {
    // The sessions are in the files of the machine. Nothing is written before the first request.
    assert_accepted(ResponsesHost::new(source(&says("hi"))));
}

fn loads_history() -> ActingAgent {
    let history = HistorySetup {
        id: "test".into(),
        loads: true,
        ..HistorySetup::default()
    };
    says("hi").with_setup(AgentSetup {
        histories: vec![history],
        ..AgentSetup::default()
    })
}

#[test]
fn test_init_rejects_history_provider_with_load_messages() {
    assert_refused(host(&loads_history()), "HistoryProvider");
}

#[test]
fn test_init_allows_history_provider_with_load_messages_for_agent_history() {
    let agent = chat(&recording()).provider(History::new(SessionHistory::new()));
    let host = host_of(shared(agent.build().unwrap()));
    assert_accepted(host.history(HistorySource::Agent));
}

#[test]
fn test_init_rejects_default_service_continuation_for_agent_server_history() {
    let named = ChatOptions {
        conversation_id: Some("service-thread".into()),
        ..ChatOptions::default()
    };
    for (name, options) in [
        ("conversation_id", named),
        (
            "previous_response_id",
            extra("previous_response_id", "service-thread"),
        ),
        ("conversation", extra("conversation", "service-thread")),
    ] {
        assert_refused(host_of(shared(with_options(&storing(), &options))), name);
    }
}

#[test]
fn test_init_allows_default_conversation_id_for_agent_history() {
    let options = ChatOptions {
        conversation_id: Some("service-thread".into()),
        ..ChatOptions::default()
    };
    let host = host_of(shared(with_options(&storing(), &options)));
    assert_accepted(host.history(HistorySource::Agent));
}

#[test]
fn test_init_rejects_custom_agent_for_agent_server_history() {
    assert_refused(host(&custom()), "history_source='agent_managed'");
}

#[test]
fn test_init_requires_storage_capability_for_agent_server_history() {
    // An agent that cannot say who keeps its messages has no setup.
    assert_refused(host(&custom()), "require a RawAgent");
    let host = host(&says("hi")).history(HistorySource::InferenceService);
    assert_refused(host, "STORES_BY_DEFAULT");
}

#[test]
fn test_failed_init_does_not_mutate_agent() {
    let agent = Arc::new(with_options(&recording(), &storing_option(true)));
    let source = AgentSource::from_shared(Arc::clone(&agent) as Arc<dyn Agent>).unwrap();
    assert_refused(host_of(source).recover_background(), "background_recovery");
    assert_eq!(agent.options().store, Some(true));
}

#[test]
fn test_init_rejects_background_recovery_without_provider_background() {
    assert_refused(
        host(&says("hi")).recover_background(),
        "background_recovery",
    );
}

#[tokio::test]
async fn test_non_steerable_background_still_uses_outer_response_id() {
    let caller = Caller::local(host(&agent(stream(vec![vec![text("finished")]]))));
    let more = json!({"store": true, "background": true});
    let pending = caller.say_with("hello", false, more).await;
    assert_eq!(pending.status, 200);
    let id = pending.id();
    let last = caller.until_done(&id).await;
    assert_eq!(last["id"], *id);
    assert_eq!(last["status"], "completed");
    assert!(last["output"].to_string().contains("finished"));
}

#[test]
fn test_provider_background_rejects_steering_and_wrong_history_source() {
    // There is no setting for steering, so only the history is left.
    let host = host_of(shared(chat(&storing()).build().unwrap()));
    assert_refused(
        host.background(BackgroundSource::InferenceService),
        "history_source='inference_service'",
    );
}

#[test]
fn test_agent_defaults_cannot_supply_platform_identity() {
    let names = [
        "session_id",
        "agent_session_id",
        "user_id",
        "call_id",
        "service_session_id",
    ];
    for name in names {
        for history in [
            HistorySource::Host,
            HistorySource::Agent,
            HistorySource::InferenceService,
        ] {
            let agent = with_options(&storing(), &extra(name, "forged"));
            assert_refused(
                host_of(shared(agent)).history(history),
                "Model defaults cannot supply Foundry platform identity",
            );
        }
    }
}

#[tokio::test]
async fn test_previous_response_requires_existing_agent_session() {
    for is_stream in [false, true] {
        for is_stored in [true, false] {
            let agent = says("hi");
            let more = json!({"previous_response_id": UNKNOWN, "store": is_stored});
            let caller = Caller::local(host(&agent));
            let reply = caller.say_with("Hello", is_stream, more).await;
            reply.assert_wrong(&format!(
                "Cannot find an existing agent session for previous_response_id={UNKNOWN}."
            ));
            assert!(agent.requests().is_empty());
        }
        let source = AgentSource::from_factory(|_: Arc<ResponsesRequest>| async {
            Err::<ActingAgent, _>(crate::support::consent())
        });
        let more = json!({"previous_response_id": UNKNOWN});
        let caller = Caller::local(host_of(source));
        let reply = caller.say_with("Hello", is_stream, more).await;
        reply.assert_wrong("Cannot find an existing agent session");
    }
}

#[tokio::test]
async fn test_previous_response_storage_failure_remains_server_error() {
    for is_stream in [false, true] {
        let agent = agent(agent_framework_testkit::Act::Stream(text_updates(
            "m",
            &["hi"],
        )));
        let sessions = Sessions::default();
        sessions.put(UNKNOWN, &Session::new());
        sessions.fail_load(Error::new(ErrorKind::Storage, SECRET));
        let caller = Caller::local(host(&agent).sessions(Arc::new(sessions)));
        let more = json!({"previous_response_id": UNKNOWN});
        let reply = caller.say_with("Hello", is_stream, more).await;
        assert_eq!(reply.failure().0, "server_error");
        assert!(!reply.body.contains("session-storage-secret"));
        assert!(agent.requests().is_empty());
    }
}

#[test]
fn test_rejects_workflow_agent_before_sdk_construction() {
    let heard = Notes::default();
    let source = AgentSource::<ResponsesRequest>::new(as_agent(&heard));
    let error = source.err().unwrap();
    assert!(error.message().contains("do not support WorkflowAgent"));
    assert_eq!(heard.len(), 0);
}
