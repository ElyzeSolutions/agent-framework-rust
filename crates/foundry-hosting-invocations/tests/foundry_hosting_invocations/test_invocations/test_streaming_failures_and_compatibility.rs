//! A stream that breaks.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_foundry_hosting::{AgentSource, SessionConflict};
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsHost};
use agent_framework_testkit::{Act, ActingAgent, Logs, Recorder, text_updates};
use serde_json::json;

use super::host;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reader, delta, done, events, until};

fn secret(text: &str) -> Error {
    Error::new(ErrorKind::ChatClient, text)
}

/// Writes into its session when the final answer is made.
struct Finalizing {
    info: AgentInfo,
    is_broken: bool,
}

impl Agent for Finalizing {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let session = request.session.unwrap();
        session.set("started", true);
        let is_broken = self.is_broken;
        let agent = ActingAgent::streaming(&["ready"]);
        let inner = agent.respond(RunRequest::default());
        inner.map_response(move |answer| {
            if is_broken {
                return Err(secret("private finalizer details"));
            }
            session.set("finalized", true);
            Ok(answer)
        })
    }
}

fn finalizing(is_broken: bool, sessions: &Sessions) -> Caller {
    let info = AgentInfo::default();
    let source = AgentSource::new(Finalizing { info, is_broken }).unwrap();
    Caller::local(InvocationsHost::new(source).sessions(Arc::new(sessions.clone())))
}

fn failing_factory(sessions: &Sessions) -> InvocationsHost {
    let source = AgentSource::from_factory(|_: Arc<InvocationRequest>| async {
        Err::<ActingAgent, _>(secret("secret agent initialization failure"))
    });
    InvocationsHost::new(source).sessions(Arc::new(sessions.clone()))
}

#[tokio::test]
async fn test_completed_response_stream_finalizes_on_released_core_without_close() {
    let sessions = Sessions::default();
    let reply = finalizing(false, &sessions).say("hello", true).await;
    assert_eq!(reply.text(), "ready");
    assert_eq!(sessions.state("session", "started"), Some(json!(true)));
    assert_eq!(sessions.state("session", "finalized"), Some(json!(true)));
}

#[tokio::test]
async fn test_provider_stream_failure_is_framed_and_persists_safe_state() {
    for has_delta in [false, true] {
        let logs = Logs::start();
        let sessions = Sessions::default();
        let texts: &[&str] = if has_delta { &["partial"] } else { &[] };
        let act = Act::Break(
            text_updates("msg-1", texts),
            secret("private provider details"),
        );
        let caller = Caller::local(host(&ActingAgent::new(act), &sessions));
        let reply = caller.say("hello", true).await;
        reply.assert_broken();
        assert_eq!(reply.deltas(), texts);
        let logs = logs.texts().join("\n");
        assert!(!reply.body.contains("private provider details"));
        assert!(!logs.contains("private provider details"));
        assert!(logs.contains("Invocations agent stream failed") && logs.contains("error_type"));
        assert_eq!(sessions.state("session", "runs"), Some(json!(1)));
    }
}

#[tokio::test]
async fn test_factory_failure_before_first_sse_event_is_sanitized() {
    for is_sensitive in [false, true] {
        let logs = Logs::start();
        let sessions = Sessions::default();
        let value = is_sensitive.to_string();
        let variables = [
            ("ENABLE_INSTRUMENTATION", value.as_str()),
            ("ENABLE_SENSITIVE_DATA", value.as_str()),
        ];
        let telemetry = Recorder::default().telemetry(&variables).unwrap();
        let caller = Caller::local(failing_factory(&sessions).telemetry(telemetry));
        let reply = caller.say("hello", true).await;
        reply.assert_unprepared();
        assert_eq!(reply.events().len(), 1);
        let logs = logs.texts().join("\n");
        assert!(logs.contains("Invocations agent stream failed"));
        // The text can have a part of a request, so it needs the switch for private data.
        let has_text = logs.contains("secret agent initialization failure");
        assert_eq!(has_text, is_sensitive);
        assert_eq!(sessions.contexts().len(), 0);
    }
}

#[tokio::test]
async fn test_http_stream_failure_before_first_delta_is_an_error_event() {
    let caller = Caller::local(failing_factory(&Sessions::default()));
    let reply = caller.say("hello", true).await;
    assert_eq!(reply.status, 200);
    assert!(reply.is_stream());
    assert_eq!(reply.events().len(), 1);
    reply.assert_unprepared();
    assert!(!reply.body.contains("secret"));
}

/// The body of an answer can be dropped in another task than the one that asked.
#[tokio::test]
async fn test_cross_task_stream_close_restores_context_and_saves_session() {
    let agent = ActingAgent::new(Act::Wait(text_updates("msg-1", &["first"])));
    let sessions = Sessions::default();
    let caller = Caller::local(host(&agent, &sessions));
    let body = json!({"messages": "hello", "stream": true});
    let mut reader = Reader::new(caller.open(&body).await);
    assert_eq!(events(&reader.next().await.unwrap()), [delta("first")]);
    tokio::spawn(async move { drop(reader) }).await.unwrap();
    until(|| sessions.state("session", "runs") == Some(json!(1))).await;
    assert_eq!(agent.open_runs(), 0);
    assert_eq!(
        &*sessions.contexts()[0].session_id.clone().unwrap(),
        "session"
    );
}

#[tokio::test]
async fn test_finalizer_failure_after_delta_never_emits_done() {
    let sessions = Sessions::default();
    let reply = finalizing(true, &sessions).say("hello", true).await;
    reply.assert_broken();
    assert_eq!(reply.events().len(), 2);
    assert_eq!(reply.deltas(), ["ready"]);
    assert_eq!(sessions.state("session", "started"), Some(json!(true)));
}

#[tokio::test]
async fn test_save_failure_after_delta_does_not_report_success() {
    let logs = Logs::start();
    let sessions = Sessions::default();
    sessions.fail_save(Some(secret("private write failure")));
    let caller = Caller::local(host(&ActingAgent::streaming(&["one"]), &sessions));
    let reply = caller.say("hello", true).await;
    reply.assert_broken();
    assert_eq!(reply.events().len(), 2);
    assert_eq!(reply.deltas(), ["one"]);
    let logs = logs.texts().join("\n");
    assert!(!logs.contains("private write failure"));
    assert!(logs.contains("Failed to persist invocation session") && logs.contains("error_type"));
}

#[tokio::test]
async fn test_custom_store_conflict_is_reported_as_a_session_conflict() {
    for is_stream in [false, true] {
        let sessions = Sessions::default();
        let conflict = Error::new(ErrorKind::Storage, "a private conflict detail");
        sessions.fail_save(Some(conflict.with_source(SessionConflict)));
        let caller = Caller::local(host(&ActingAgent::streaming(&["ok"]), &sessions));
        let reply = caller.say("hello", is_stream).await;
        reply.assert_conflict();
        assert!(!reply.body.contains("private conflict detail"));
        assert!(!reply.body.contains(&done("session").0) || !is_stream);
    }
}

#[tokio::test]
async fn test_invalid_json_uses_client_status_on_actual_http_route() {
    let agent = ActingAgent::saying("ok");
    let caller = Caller::local(host(&agent, &Sessions::default()));
    let response = caller.ask("POST", "/invocations", r#"{"messages":"#).await;
    let reply = crate::support::read(response).await;
    assert_eq!(reply.headers["content-type"], "application/json");
    reply.assert_failure(
        400,
        "invalid_request",
        "The request body is not valid JSON.",
    );
    assert_eq!(agent.requests().len(), 0);
}
