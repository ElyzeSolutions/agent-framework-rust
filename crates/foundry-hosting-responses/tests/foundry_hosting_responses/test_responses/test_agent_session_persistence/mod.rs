//! What a host saves between two answers.

mod conversations;
mod fields;
mod input;
mod keeps;
mod parser;
pub(in crate::test_responses) mod provider;
mod service;
mod stops;
mod writers;

use std::sync::Arc;

use agent_framework_agent::FileHistory;
use agent_framework_core::{History, keys};
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost};
use agent_framework_testkit::{ActingAgent, FakeClient, Logs};
use serde_json::json;

use crate::support::models::{
    chat, heard, kept, recording, shared, store_options, storing, storing_option, threads,
    with_options,
};
use crate::support::sessions::Sessions;
use crate::support::{Caller, answers, host, host_of, hosted, local, says, updates_of};
use agent_framework_core::ChatOptions;
use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::FoundryServer;
use agent_framework_testkit::Act;

const SOURCES: [HistorySource; 3] = [
    HistorySource::Host,
    HistorySource::Agent,
    HistorySource::InferenceService,
];
const UNKNOWN: &str = "caresp_00000000000000000000000000000000000000000000000000";

/// A caller of a host for an agent with this model, and the saved sessions.
fn talk(client: &FakeClient, history: HistorySource) -> (Caller, Sessions) {
    let (host, sessions) = kept(chat(client).build().unwrap(), history);
    (Caller::local(host), sessions)
}

fn caller_in(host: ResponsesHost, sandbox: &str) -> Caller {
    Caller::new(host, hosted(sandbox))
        .as_user("user-1")
        .with_header("x-agent-foundry-call-id", "call-1")
}

#[tokio::test]
async fn test_previous_response_cannot_cross_sandbox() {
    for history in SOURCES {
        for is_stream in [false, true] {
            let client = storing();
            let (sessions, store) = (Sessions::default(), answers());
            let make = || {
                let host = host_of(shared(chat(&client).build().unwrap())).history(history);
                let host = host.sessions(Arc::new(sessions.clone()));
                host.responses(Arc::clone(&store))
            };
            let first_place = caller_in(make(), "sandbox-a");
            let more = json!({"agent_session_id": "sandbox-a", "store": true});
            let first = first_place.say_with("hello", false, more).await;
            let original = first.complete();
            let second_place = caller_in(make(), "sandbox-b");
            for id in [first.id().as_str(), UNKNOWN] {
                let more = json!({"agent_session_id": "sandbox-b", "previous_response_id": id});
                let reply = second_place.say_with("continue", is_stream, more).await;
                reply.assert_wrong(&format!(
                    "Cannot find an existing agent session for previous_response_id={id}."
                ));
                assert!(!reply.body.contains("recorded"));
            }
            assert_eq!(client.calls(), 1);
            let path = format!("/responses/{}", first.id());
            assert_eq!(first_place.get(&path).await.json(), original);
        }
    }
}

#[tokio::test]
async fn test_hosted_invalid_identity_fails_without_running_agent() {
    let cases = [
        (
            "sandbox-1",
            "sandbox-1",
            None,
            "trusted user ID and call ID",
        ),
        (
            "",
            "caller-session",
            Some("call-1"),
            "FOUNDRY_AGENT_SESSION_ID",
        ),
        (
            "sandbox-1",
            "caller-session",
            Some("call-1"),
            "does not match",
        ),
    ];
    for (platform, named, call, text) in cases {
        let agent = says("hi");
        let mut caller = Caller::new(host(&agent), hosted(platform)).as_user("user-1");
        if let Some(call) = call {
            caller = caller.with_header("x-agent-foundry-call-id", call);
        }
        let more = json!({"agent_session_id": named});
        let reply = caller.say_with("hi", true, more).await;
        reply.assert_failed(text);
        assert_eq!(reply.events_of("response.failed").len(), 1);
        assert!(reply.events_of("response.completed").is_empty());
        assert!(agent.requests().is_empty());
    }
}

#[tokio::test]
async fn test_previous_response_chain_restores_session_state() {
    let agent = says("turn");
    let sessions = Sessions::default();
    let caller = Caller::local(host(&agent).sessions(Arc::new(sessions.clone())));
    let first = caller.say("Hello", false).await;
    let second = caller.follow("Hello", false, &first).await;
    let third = caller.follow("Hello", false, &first).await;
    // Each run of the agent counts itself in the session.
    for (reply, count) in [(&first, 1), (&second, 2), (&third, 2)] {
        reply.complete();
        assert_eq!(sessions.state(&reply.id(), "runs"), Some(json!(count)));
    }
    let ids =
        [first, second, third].map(|reply| sessions.get(&reply.id()).unwrap().id().to_owned());
    assert!(ids[0] == ids[1] && ids[1] == ids[2]);
}

#[tokio::test]
async fn test_responses_history_is_not_duplicated_by_default_local_history() {
    let client = recording();
    let (caller, sessions) = talk(&client, HistorySource::Host);
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    second.complete();
    let expected = [vec!["first"], vec!["first", "recorded", "second"]];
    assert_eq!(heard(&client), expected);
    for reply in [first, second] {
        assert_eq!(sessions.state(&reply.id(), keys::HISTORY), None);
    }
}

#[tokio::test]
async fn test_explicit_history_cap_limits_prior_items_without_dropping_current_input() {
    for limit in [1, 3] {
        let client = recording();
        let host = host_of(shared(chat(&client).build().unwrap()));
        let caller = Caller::local(host.most_history_items(limit));
        let first = caller.say("first", false).await;
        let second = caller.follow("second", false, &first).await;
        caller.follow("third", false, &second).await.complete();
        let mut expected = ["first", "recorded", "second", "recorded"][4 - limit..].to_vec();
        expected.push("third");
        assert_eq!(heard(&client)[2], expected);
    }
}

#[tokio::test]
async fn test_agent_server_history_disables_service_storage() {
    let client = storing();
    let agent = with_options(&client, &storing_option(true));
    let (host, sessions) = kept(agent, HistorySource::Host);
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    second.complete();
    let expected = [vec!["first"], vec!["first", "recorded", "second"]];
    assert_eq!(heard(&client), expected);
    assert_eq!(store_options(&client), [Some(false), Some(false)]);
    assert_eq!(threads(&client), [None, None]);
    assert_eq!(sessions.get(&second.id()).unwrap().service_id(), None);
}

#[test]
fn test_host_history_rejects_storing_default_without_mutating_it() {
    let agent = with_options(&recording(), &storing_option(true));
    let server = FoundryServer::from(local()).with(host_of(shared(agent.clone())));
    let error = server.err().unwrap();
    assert!(
        error
            .message()
            .contains("Remove that developer-owned default")
    );
    assert_eq!(agent.options().store, Some(true));
}

#[tokio::test]
async fn test_host_history_preserves_non_storing_client_default() {
    let client = recording();
    let agent = with_options(&client, &storing_option(false));
    let caller = Caller::local(host_of(shared(agent)));
    caller.say("Hello", false).await.complete();
    assert_eq!(store_options(&client), [Some(false)]);
}

#[tokio::test]
async fn test_agent_history_does_not_forward_runtime_options_to_custom_agent() {
    let agent = ActingAgent::streaming(&["ok"]);
    let caller = Caller::local(host(&agent).history(HistorySource::Agent));
    let more = json!({"temperature": 0.5});
    caller.say_with("first", false, more).await.complete();
    let requests = agent.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].options.temperature, None);
}

#[tokio::test]
async fn test_agent_history_uses_provider_with_nonstoring_defaults() {
    let client = storing();
    let agent = with_options(&client, &storing_option(false));
    let (host, sessions) = kept(agent, HistorySource::Agent);
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    second.complete();
    let expected = [vec!["first"], vec!["first", "recorded", "second"]];
    assert_eq!(heard(&client), expected);
    assert_eq!(store_options(&client), [Some(false), Some(false)]);
    let saved = sessions.get(&second.id()).unwrap();
    assert!(saved.contains(keys::HISTORY));
    assert_eq!(saved.service_id(), None);
}

#[tokio::test]
async fn test_store_false_neither_saves_session_nor_stores_inner_response() {
    for history in SOURCES {
        let client = storing();
        let (host, sessions) = kept(with_options(&client, &storing_option(true)), history);
        let more = json!({"store": false});
        let reply = Caller::local(host).say_with("one shot", false, more).await;
        reply.complete();
        assert!(sessions.saved().is_empty() && sessions.loads().is_empty());
        assert_eq!(store_options(&client), [Some(false)]);
        assert_eq!(threads(&client), [None]);
    }
}

#[tokio::test]
async fn test_store_false_rejects_external_history_and_custom_agent() {
    let folder = tempfile::tempdir().unwrap();
    let history = FileHistory::new(folder.path()).unwrap();
    let client = recording();
    let agent = chat(&client)
        .provider(History::new(history))
        .build()
        .unwrap();
    let (host, _) = kept(agent, HistorySource::Agent);
    let more = json!({"store": false});
    let reply = Caller::local(host)
        .say_with("one shot", false, more.clone())
        .await;
    reply.assert_failed("external HistoryProvider");
    assert_eq!(client.calls(), 0);

    let agent = ActingAgent::streaming(&["ok"]);
    let (host, _) = kept(agent.clone(), HistorySource::Agent);
    let reply = Caller::local(host).say_with("one shot", false, more).await;
    reply.assert_failed("custom agent");
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_default_parser_does_not_forward_request_fields_as_run_options() {
    let logs = Logs::start();
    let client = recording();
    let defaults = ChatOptions {
        temperature: Some(0.2),
        max_tokens: Some(256),
        ..ChatOptions::default()
    };
    let caller = Caller::local(host_of(shared(with_options(&client, &defaults))));
    let more = json!({
        "instructions": "caller override",
        "tools": [{"type": "function", "name": "caller_tool", "parameters": {"type": "object"}}],
        "tool_choice": {"type": "web_search_preview"},
        "temperature": 0.8,
        "max_output_tokens": 300,
        "max_tokens": 150,
        "session_id": "forged-sandbox",
    });
    caller.say_with("hello", false, more).await.complete();
    let request = &client.requests()[0];
    assert_eq!(request.options.temperature, Some(0.2));
    assert_eq!(request.options.max_tokens, Some(256));
    assert!(request.options.instructions.is_none() && request.options.tools.is_empty());
    assert!(!request.options.extra.contains_key("session_id"));
    let warnings = logs.warnings().join("\n");
    let names =
        "instructions, max_output_tokens, max_tokens, session_id, temperature, tool_choice, tools";
    assert!(warnings.contains(names), "{warnings}");
    assert!(warnings.contains("Supply parse_input to consume them."));
}

/// An agent that says one text after another.
fn says_all(texts: &[&str]) -> ActingAgent {
    let act = |text: &&str| Act::Stream(updates_of(vec![Message::assistant(*text)]));
    let mut acts = texts.iter().map(act);
    let first = crate::support::agent(acts.next().unwrap());
    acts.fold(first, ActingAgent::then)
}
