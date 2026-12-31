//! A run that fails.

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_testkit::{Act, ActingAgent, Logs, agent_update};
use serde_json::json;

use crate::support::{Caller, agent, content, host, text, types};

const SECRET: &str = "stream-secret at C:\\sensitive\\stream.py";

/// Says these contents and fails then.
fn failing(contents: Vec<Content>) -> ActingAgent {
    let updates = contents.into_iter().map(|it| agent_update(None, vec![it]));
    agent(Act::Break(
        updates.collect(),
        Error::new(ErrorKind::Other, SECRET),
    ))
}

#[tokio::test]
async fn test_non_streaming_run_failure_emits_response_failed() {
    let reply = Caller::local(host(&failing(vec![])))
        .say("hello", false)
        .await;
    reply.assert_broken();
    assert!(!reply.body.contains("secret"));
}

#[tokio::test]
async fn test_streaming_run_failure_emits_response_failed() {
    let reply = Caller::local(host(&failing(vec![text("partial ")])))
        .say("hello", true)
        .await;
    reply.assert_broken();
    let events = reply.events();
    let types = types(&events);
    assert_eq!(types[..2], ["response.created", "response.in_progress"]);
    assert_eq!(types.last(), Some(&"response.failed"));
    assert!(!types.contains(&"response.completed"));
    assert_eq!(reply.events_of("response.failed").len(), 1);
    assert_eq!(reply.answer()["id"], events[0]["response"]["id"]);
    assert!(!reply.body.contains("secret"));
}

#[tokio::test]
async fn test_streaming_run_failure_drains_pending_output_item() {
    let reply = Caller::local(host(&failing(vec![text("hello ")])))
        .say("hello", true)
        .await;
    let count = |kind: &str| reply.events_of(kind).len();
    assert_eq!(count("response.output_item.added"), 1);
    assert_eq!(count("response.output_item.done"), 1);
    assert_eq!(count("response.failed"), 1);
}

#[tokio::test]
async fn test_streaming_run_failure_includes_usage() {
    let counts = json!({
        "input_token_count": 8, "output_token_count": 3, "cache_read_input_token_count": 2,
        "reasoning_output_token_count": 1,
    });
    let usage = content(json!({"type": "usage", "usage_details": counts}));
    let reply = Caller::local(host(&failing(vec![usage])))
        .say("hello", true)
        .await;
    reply.assert_broken();
    let expected = json!({
        "input_tokens": 8, "input_tokens_details": {"cached_tokens": 2, "cache_write_tokens": 0},
        "output_tokens": 3, "output_tokens_details": {"reasoning_tokens": 1}, "total_tokens": 11,
    });
    assert_eq!(reply.answer()["usage"], expected);
}

#[tokio::test]
async fn test_failure_diagnostics_respect_sensitive_data() {
    for is_sensitive in [false, true] {
        let logs = Logs::start();
        let telemetry = crate::support::telemetry(is_sensitive);
        let host = host(&failing(vec![])).telemetry(telemetry);
        let reply = Caller::local(host).say("hello", true).await;
        reply.assert_broken();
        assert!(!reply.body.contains("secret"));
        let lines = logs.texts();
        let lines: Vec<_> = lines
            .iter()
            .filter(|line| line.contains("Hosted Responses failure"))
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("error_type"));
        assert_eq!(lines[0].contains("secret"), is_sensitive);
    }
}
