//! Fields of a request that nobody reads.

use agent_framework_core::types::{Content, ContinuationToken, FinishReason};
use agent_framework_foundry_hosting::{ExtraFields, FoundryServer};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_testkit::{Act, ActingAgent, Logs, agent_update};
use http::StatusCode;
use serde_json::{Value, json};

use crate::support::{Caller, Reply, agent, host, local};

fn strict(rule: ExtraFields, prefix: &str) -> (Caller, ActingAgent) {
    let agent = ActingAgent::streaming(&["ok"]);
    let host = host(&agent).history(HistorySource::Agent);
    let host = host.extra_fields(rule).prefix(prefix);
    (Caller::local(host), agent)
}

fn error(reply: &Reply) -> Value {
    assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{reply:?}");
    let kind = reply.headers["content-type"].to_str().unwrap();
    assert!(kind.starts_with("application/json"));
    reply.json()["error"].clone()
}

#[tokio::test]
async fn test_extra_fields_error_policy_rejects_request() {
    let fields = [
        ("new", json!({"new": "testing"})),
        ("temperature", json!({"temperature": 0.8})),
        ("extra_body", json!({"extra_body": {"new": "testing"}})),
    ];
    for (name, field) in fields {
        for (prefix, path) in [("", "/responses"), ("/v1", "/v1/responses")] {
            for is_stream in [false, true] {
                let (caller, agent) = strict(ExtraFields::Refuse, prefix);
                let mut body = json!({"input": "hello", "stream": is_stream});
                body[name] = field[name].clone();
                let answer = caller.ask("POST", path, body.to_string()).await;
                let error = error(&crate::support::read(answer).await);
                assert_eq!(error["code"], "unsupported_parameter");
                assert_eq!(error["type"], "invalid_request_error");
                let text = error["message"].as_str().unwrap();
                assert!(text.contains("Supply parse_input") && text.contains(name));
                assert!(agent.requests().is_empty());
            }
        }
    }
}

#[tokio::test]
async fn test_extra_fields_error_policy_handles_root_path() {
    let agent = ActingAgent::streaming(&["ok"]);
    let host = host(&agent).history(HistorySource::Agent);
    let host = host.extra_fields(ExtraFields::Refuse);
    let server = FoundryServer::from(local()).with(host).unwrap();
    // The server is a part of a bigger one.
    let router = axum::Router::new().nest("/root", server.into_router());
    let caller = Caller::of_router(router);
    let body = json!({"input": "hello", "temperature": 0.8}).to_string();
    let answer = caller.ask("POST", "/root/responses", body).await;
    let error = error(&crate::support::read(answer).await);
    assert!(error["message"].as_str().unwrap().contains("temperature"));
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_extra_fields_error_policy_accepts_consumed_fields() {
    for is_stream in [false, true] {
        let (caller, agent) = strict(ExtraFields::Refuse, "");
        let more = json!({"metadata": {"key": "value"}});
        let reply = caller.say_with("hello", is_stream, more).await;
        reply.complete();
        assert_eq!(reply.is_stream(), is_stream);
        assert_eq!(agent.requests().len(), 1);
    }
}

#[tokio::test]
async fn test_extra_fields_error_policy_preserves_sdk_body_validation() {
    for (body, code) in [("{", "invalid_request_error"), ("[]", "invalid_request")] {
        let (caller, agent) = strict(ExtraFields::Refuse, "");
        let answer = caller.ask("POST", "/responses", body).await;
        let error = error(&crate::support::read(answer).await);
        assert_eq!(error["code"], code);
        assert!(agent.requests().is_empty());
    }
}

#[tokio::test]
async fn test_custom_agent_extra_fields_warning_policy() {
    for (rule, warns) in [(ExtraFields::Warn, true), (ExtraFields::Ignore, false)] {
        let logs = Logs::start();
        let (caller, _) = strict(rule, "");
        let more = json!({"temperature": 0.5});
        caller.say_with("Hello", false, more).await.complete();
        let text = "not allowed by the default input parser: temperature";
        assert_eq!(logs.warnings().join("\n").contains(text), warns);
    }
}

fn token() -> ContinuationToken {
    let token = json!({"response_id": "private-provider-token"});
    serde_json::from_value(token).unwrap()
}

#[tokio::test]
async fn test_streaming_continuation_requires_an_unfinished_final_response() {
    let cases = [
        (None, "failed"),
        (Some(FinishReason::STOP), "completed"),
        (Some(FinishReason::LENGTH), "incomplete"),
    ];
    for (reason, status) in cases {
        let mut first = agent_update(None, vec![]);
        first.continuation_token = Some(token());
        let mut updates = vec![first];
        if let Some(reason) = reason {
            let mut last = agent_update(None, vec![Content::text("finished")]);
            last.continuation_token = (reason == FinishReason::LENGTH).then(token);
            last.finish_reason = Some(reason);
            updates.push(last);
        }
        let caller = Caller::local(host(&agent(Act::Stream(updates))));
        let reply = caller.say("hello", false).await;
        assert_eq!(reply.answer()["status"], status, "{reply:?}");
        assert!(!reply.body.contains("private-provider-token"));
    }
}
