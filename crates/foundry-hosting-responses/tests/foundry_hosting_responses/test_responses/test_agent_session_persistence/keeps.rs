//! When a session is saved, and what is in it.

use agent_framework_core::keys;
use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_testkit::{Act, FakeClient, Logs, tool};
use serde_json::json;

use super::talk;
use crate::support::models::{
    THREAD, chat, heard, kept, recording, store_options, storing, storing_option, with_options,
};
use crate::support::sessions::Sessions;
use crate::support::{Caller, agent, call, host, says};
use std::sync::Arc;

const SECRET: &str = "session-storage-secret at C:\\sensitive\\session_store.py";

/// A caller of an agent that does this, with its sessions.
fn acting(act: Act) -> (Caller, Sessions) {
    let sessions = Sessions::default();
    let host = host(&agent(act)).sessions(Arc::new(sessions.clone()));
    (Caller::local(host), sessions)
}

fn broken() -> Act {
    Act::Break(vec![], Error::new(ErrorKind::Agent, "agent failed"))
}

#[tokio::test]
async fn test_http_outer_storage_is_independent_of_inner_service_history() {
    let client = storing();
    let (caller, sessions) = talk(&client, HistorySource::InferenceService);
    let stored = caller.say("remember me", false).await;
    stored.complete();
    let path = format!("/responses/{}", stored.id());
    assert_eq!(caller.get(&path).await.answer()["id"], *stored.id());
    let more = json!({"store": false});
    let once = caller.say_with("one shot", false, more).await;
    once.complete();
    let missing = caller.get(&format!("/responses/{}", once.id())).await;
    assert_eq!(missing.status, 404);
    assert_eq!(store_options(&client), [Some(true), Some(false)]);
    let saved = sessions.get(&stored.id()).unwrap();
    assert_eq!(saved.service_id(), Some(json!(THREAD)));
    assert!(sessions.get(&once.id()).is_none());
}

#[tokio::test]
async fn test_http_outer_background_polling_is_independent_of_history_source() {
    for history in [HistorySource::InferenceService, HistorySource::Agent] {
        let is_service = history == HistorySource::InferenceService;
        let client = storing();
        let agent = if is_service {
            chat(&client).build().unwrap()
        } else {
            with_options(&client, &storing_option(false))
        };
        let caller = Caller::local(kept(agent, history).0);
        let more = json!({"store": true, "background": true});
        let pending = caller.say_with("background", false, more).await;
        let answer = caller.until_done(&pending.id()).await;
        assert_eq!(answer["status"], "completed");
        assert_eq!(answer["id"], *pending.id());
        assert!(!answer.to_string().contains(THREAD));
        assert_eq!(store_options(&client), [Some(is_service)]);
        let more = json!({"store": false, "background": true});
        let refused = caller.say_with("invalid", false, more).await;
        assert_eq!(refused.status, 400);
    }
}

#[tokio::test]
async fn test_agent_history_uses_in_memory_history_from_session_store() {
    let client = recording();
    let agent = with_options(&client, &storing_option(false));
    let (host, sessions) = kept(agent, HistorySource::Agent);
    let caller = Caller::local(host);
    let first = caller.say("first", false).await;
    let second = caller.follow("second", false, &first).await;
    second.complete();
    let expected = [vec!["first"], vec!["first", "recorded", "second"]];
    assert_eq!(heard(&client), expected);
    assert!(sessions.get(&second.id()).unwrap().contains(keys::HISTORY));
}

#[tokio::test]
async fn test_client_that_ignores_disabled_storage_fails_without_saving_session() {
    let logs = Logs::start();
    let mut answer = agent_framework_testkit::say("recorded");
    answer.conversation_id = Some(THREAD.to_owned());
    let (caller, sessions) = talk(&FakeClient::new([answer]), HistorySource::Host);
    let reply = caller.say("first", false).await;
    reply.assert_failed("stored this turn server-side");
    let lines = logs.texts().join("\n");
    assert!(!lines.contains("stored this turn server-side"));
    assert!(lines.contains("stored output validation"), "{lines}");
    assert!(sessions.get(&reply.id()).is_none());
}

#[tokio::test]
async fn test_per_service_call_persistence_preserves_function_loop_history() {
    let ask = vec![call(
        "call_1",
        "lookup_weather",
        json!({"location": "Seattle"}),
    )];
    let client = FakeClient::new([
        agent_framework_testkit::answer(ask),
        agent_framework_testkit::say("It is sunny in Seattle."),
    ]);
    let weather = tool("lookup_weather", &["location"], |values| {
        format!("Weather in {}: sunny", values["location"].as_str().unwrap())
    });
    let agent = chat(&client).tools(weather).save_each_call(true);
    let (host, sessions) = kept(agent.build().unwrap(), HistorySource::Host);
    let reply = Caller::local(host).say("What is the weather?", false).await;
    reply.complete();
    let request = &client.requests()[1];
    let contents = request.messages.visible().flat_map(|it| &it.contents);
    let kinds: Vec<&str> = contents.map(Content::type_name).collect();
    assert_eq!(kinds, ["text", "function_call", "function_result"]);
    let call = request.messages.visible().nth(1).unwrap().contents[0]
        .as_function_call()
        .unwrap();
    assert_eq!(call.call_id, "call_1");
    let result = request.messages.visible().nth(2).unwrap().contents[0].as_function_result();
    assert_eq!(result.unwrap().call_id, "call_1");
    assert_eq!(sessions.state(&reply.id(), keys::HISTORY), None);
}

#[tokio::test]
async fn test_run_saves_final_session_state() {
    let (caller, sessions) = acting(crate::support::stream(vec![vec![crate::support::text(
        "done",
    )]]));
    let reply = caller.say("Hello", true).await;
    reply.complete();
    assert_eq!(sessions.state(&reply.id(), "runs"), Some(json!(1)));
}

#[tokio::test]
async fn test_failed_run_still_saves_mutated_session() {
    let (caller, sessions) = acting(broken());
    let reply = caller.say("Hello", false).await;
    reply.assert_broken();
    assert_eq!(sessions.state(&reply.id(), "runs"), Some(json!(1)));
}

#[tokio::test]
async fn test_run_save_failure_emits_failed_response() {
    let sessions = Sessions::default();
    sessions.fail_save(Some(Error::new(ErrorKind::Storage, SECRET)));
    let host = host(&says("done")).sessions(Arc::new(sessions.clone()));
    let reply = Caller::local(host).say("Hello", true).await;
    reply.assert_broken();
    assert!(reply.events_of("response.completed").is_empty());
    assert_eq!(sessions.saved().len(), 1);
}

#[tokio::test]
async fn test_run_and_save_failure_emit_one_combined_failure() {
    let logs = Logs::start();
    let (caller, sessions) = acting(broken());
    sessions.fail_save(Some(Error::new(ErrorKind::Storage, SECRET)));
    let reply = caller.say("Hello", true).await;
    reply.assert_broken();
    assert_eq!(reply.events_of("response.failed").len(), 1);
    assert!(!reply.body.contains("agent failed") && !reply.body.contains("secret"));
    let lines = logs.texts().join("\n");
    assert!(!lines.contains("session-storage-secret"));
    assert!(
        lines.contains("Failed to persist the Agent Framework session after an agent failure"),
        "{lines}"
    );
}
