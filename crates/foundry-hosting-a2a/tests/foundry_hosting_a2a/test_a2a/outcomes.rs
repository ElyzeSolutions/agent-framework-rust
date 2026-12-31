//! How a task ends or waits.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ComputerCall, ComputerResult, Content, ContinuationToken,
    Error, ErrorKind, FunctionResult, JsonMap,
};
use agent_framework_testkit::{Act, ActingAgent, Logs, Recorder, agent_update, text_updates};
use serde_json::{Value, json};

use crate::support::sessions::Sessions;
use crate::support::tools::CONSENT_LINK;
use crate::support::{Caller, host, state, status_parts, text};

const FAILED: &str = "The agent could not complete the request.";

fn consent_error(link: &str) -> Error {
    let mut request = Content::consent_request(link);
    let label = JsonMap::from_iter([("server_label".to_owned(), json!("learn"))]);
    let properties = &mut request.additional_properties;
    properties.insert("openai".to_owned(), Value::Object(label));
    Error::new(ErrorKind::UserInputRequired, "a consent is missing").with_detail(vec![request])
}

/// The state of the task after these updates.
async fn end(updates: Vec<AgentResponseUpdate>) -> Value {
    let agent = ActingAgent::new(Act::Stream(updates));
    Caller::local(host(agent)).send(text("hi")).await
}

#[tokio::test]
async fn test_task_completion_uses_the_final_provider_response() {
    for is_unfinished in [false, true] {
        let mut updates = text_updates("m1", &["partial"]);
        // The update says the opposite of the answer.
        let token = || Some(ContinuationToken(JsonMap::new()));
        updates[0].continuation_token = token().filter(|_| !is_unfinished);
        let response = AgentResponse {
            continuation_token: token().filter(|_| is_unfinished),
            ..AgentResponse::default()
        };
        let agent = ActingAgent::new(Act::Both(updates, Box::new(response)));
        let task = Caller::local(host(agent)).send(text("hi")).await;
        if is_unfinished {
            assert_eq!(state(&task), "TASK_STATE_FAILED");
            let text = "A2A hosting cannot resume an unfinished provider operation.";
            assert_eq!(status_parts(&task), [json!({"text": text})]);
        } else {
            assert_eq!(state(&task), "TASK_STATE_COMPLETED");
        }
    }
}

#[tokio::test]
async fn test_function_results_settle_only_matching_caller_requests() {
    /// The ids of the calls and of the results, and whether nothing stays open.
    type Case = (
        &'static [&'static str],
        &'static [Option<&'static str>],
        bool,
    );
    let cases: [Case; 5] = [
        // The model used an id again.
        (&["a", "b"], &[Some("a")], false),
        // An old result without an id of its own fits both.
        (&["a", "b"], &[None], false),
        (&["a"], &[Some("other")], false),
        (&["a", "b"], &[Some("b"), None], true),
        (&["a"], &[None], true),
    ];
    for (calls, results, is_complete) in cases {
        let call = |id: &&str| {
            let mut call = Content::function_call("shared", "caller_tool", "{}");
            call.as_function_call_mut().unwrap().id = Some((*id).to_owned());
            call.user_input_request = true;
            agent_update(None, vec![call])
        };
        let result = |id: Option<&str>| {
            agent_update(
                None,
                vec![Content::from(FunctionResult {
                    call_id: "shared".to_owned(),
                    result: Some(json!("ok")),
                    id: id.map(str::to_owned),
                    ..FunctionResult::default()
                })],
            )
        };
        let updates = calls
            .iter()
            .map(call)
            .chain(results.iter().copied().map(result));
        let task = end(updates.collect()).await;
        if is_complete {
            assert_eq!(
                state(&task),
                "TASK_STATE_COMPLETED",
                "{calls:?} {results:?}"
            );
        } else {
            assert_eq!(state(&task), "TASK_STATE_FAILED", "{calls:?} {results:?}");
            assert_eq!(status_parts(&task), [json!({"text": FAILED})]);
        }
    }
}

#[tokio::test]
async fn test_computer_result_can_have_a_different_provider_item_id() {
    let mut call = Content::from(ComputerCall {
        id: "cu_1".to_owned(),
        call_id: "shared".to_owned(),
        actions: vec![json!({"type": "screenshot"})],
        ..ComputerCall::default()
    });
    call.user_input_request = true;
    let result = Content::from(ComputerResult {
        id: Some("cco_1".to_owned()),
        call_id: "shared".to_owned(),
        ..ComputerResult::default()
    });
    let updates = [call, result].map(|content| agent_update(None, vec![content]));
    let task = end(updates.to_vec()).await;
    assert_eq!(state(&task), "TASK_STATE_COMPLETED");
}

#[tokio::test]
async fn test_consent_request_marks_the_task_auth_required_and_resumes_with_task_id() {
    let agent = ActingAgent::new(Act::Break(Vec::new(), consent_error(CONSENT_LINK)));
    let agent = agent.then(Act::Stream(text_updates("m1", &["consented"])));
    let caller = Caller::local(host(agent.clone()).sessions(Arc::new(Sessions::default())));
    let task = caller.send(text("search")).await;
    assert_eq!(state(&task), "TASK_STATE_AUTH_REQUIRED");
    let parts = status_parts(&task);
    let expected = json!({"type": "oauth_consent_request", "consent_link": CONSENT_LINK, "server_label": "learn"});
    assert_eq!(parts[1..], [json!({"data": expected})]);
    let mut again = text("search");
    again["taskId"] = task["id"].clone();
    let resumed = caller.send(again).await;
    assert_eq!(state(&resumed), "TASK_STATE_COMPLETED");
    assert_eq!(resumed["contextId"], task["contextId"]);
    // The second run has the session of the first one.
    let session = agent.requests()[1].session.clone().unwrap();
    assert_eq!(session.get::<u64>("runs").unwrap(), Some(2));
}

#[tokio::test]
async fn test_disallowed_consent_origin_fails_without_sending_the_link() {
    let error = consent_error("https://evil.example.com/authorize");
    let agent = ActingAgent::new(Act::Break(Vec::new(), error));
    let task = Caller::local(host(agent)).send(text("search")).await;
    assert_eq!(state(&task), "TASK_STATE_FAILED");
    assert!(!task.to_string().contains("evil"));
}

#[tokio::test]
async fn test_consent_error_is_not_auth_required_when_session_persistence_fails() {
    let agent = ActingAgent::new(Act::Break(Vec::new(), consent_error(CONSENT_LINK)));
    let sessions = Sessions::default();
    let error = Error::new(ErrorKind::Storage, "session persistence failed");
    sessions.fail_save(Some(error));
    let host = host(agent).sessions(Arc::new(sessions));
    let task = Caller::local(host).send(text("search")).await;
    assert_eq!(state(&task), "TASK_STATE_FAILED");
}

#[tokio::test]
async fn test_agent_failure_sanitizes_task_and_gates_log_details() {
    for is_sensitive in [false, true] {
        let logs = Logs::start();
        let error = Error::new(ErrorKind::ChatClient, "secret detail");
        let agent = ActingAgent::new(Act::Break(Vec::new(), error));
        let value = is_sensitive.to_string();
        let variables = [
            ("ENABLE_INSTRUMENTATION", value.as_str()),
            ("ENABLE_SENSITIVE_DATA", value.as_str()),
        ];
        let telemetry = Recorder::default().telemetry(&variables).unwrap();
        let caller = Caller::local(host(agent).telemetry(telemetry));
        let task = caller.send(text("hi")).await;
        assert_eq!(state(&task), "TASK_STATE_FAILED");
        assert_eq!(status_parts(&task), [json!({"text": FAILED})]);
        assert!(!task.to_string().contains("secret"));
        let logs = logs.texts().join("\n");
        assert!(logs.contains("A2A agent turn failed"), "{logs}");
        assert_eq!(logs.contains("secret detail"), is_sensitive, "{logs}");
    }
}
