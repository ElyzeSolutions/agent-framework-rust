//! Saved answers, and callers that wait for them.

use agent_framework_azurefunctions::{HttpReply, HttpRequest};
use agent_framework_core::types::Result;
use http::Method;
use serde_json::{Value, json};

use crate::host::{CORRELATION, Echo, Host, Read};

pub const AGENT: &str = "shared-consumer";
pub const SESSION: &str = "shared-session";
pub const COMPLETED_AT: &str = "2024-01-01T00:00:00Z";
pub const EXPIRED_AT: &str = "2024-01-01T00:01:00Z";
pub const ERROR: &str = "Response failed schema validation.";
pub const EXPIRED: &str = "This request completed, but its response delivery window has expired.";

pub fn wire_response(text: &str) -> Value {
    json!({
        "messages": [{
            "role": "assistant",
            "authorName": "writer",
            "messageId": "answer-message",
            "contents": [{"$type": "text", "text": text}],
            "extensionData": {"provider": {"labels": ["message"]}},
        }],
        "responseId": "response-1",
        "agentId": "agent-1",
        "createdAt": COMPLETED_AT,
        "finishReason": "stop",
        "usage": {"inputTokenCount": 3, "outputTokenCount": 2, "totalTokenCount": 5},
        "extensionData": {"provider": {"labels": ["response"]}},
    })
}

/// A state with one finished turn.
pub fn shared_state(outcome: &str, response: Value) -> Value {
    let done = json!({
        "correlationId": CORRELATION, "outcome": outcome, "completedAt": COMPLETED_AT,
    });
    let (mut receipt, mut result) = (done.clone(), done);
    receipt["resultState"] = "available".into();
    result["response"] = response;
    if outcome == "failed" {
        result["error"] = json!({
            "code": "schema_error", "message": ERROR, "details": {"retryable": false},
        });
    }
    json!({
        "schemaVersion": "2.0.0",
        "futureRoot": {"keep": ["雪", null]},
        "data": {
            "conversationHistory": [],
            "terminalResults": {CORRELATION: result},
            "completionReceipts": {CORRELATION: receipt},
            "session": {"state": {"application": {"keep": [false, 0]}}},
            "historyBinding": {"profile": "foreign-history", "version": 42},
        },
    })
}

/// The same with an answer that is not there any more.
pub fn over(outcome: &str, availability: &str) -> Value {
    let mut state = shared_state(outcome, wire_response("Readable answer"));
    let data = &mut state["data"];
    if availability == "expired" {
        data["terminalResults"][CORRELATION]["resultExpiresAt"] = EXPIRED_AT.into();
        data["completionReceipts"][CORRELATION]["resultExpiresAt"] = EXPIRED_AT.into();
    } else {
        data["terminalResults"] = json!({});
        let receipt = &mut data["completionReceipts"][CORRELATION];
        receipt["resultState"] = "unavailable".into();
        receipt["resultUnavailableAt"] = EXPIRED_AT.into();
    }
    state
}

pub fn history_entry(is_error: bool) -> Value {
    let content = if is_error {
        json!({"$type": "error", "errorCode": "ProviderUnavailable", "message": "Legacy error"})
    } else {
        json!({"$type": "text", "text": "Legacy transcript answer"})
    };
    json!({
        "$type": "response",
        "correlationId": CORRELATION,
        "createdAt": COMPLETED_AT,
        "messages": [{"role": "assistant", "contents": [content]}],
    })
}

pub fn legacy(version: &str, is_error: bool) -> Value {
    json!({
        "schemaVersion": version,
        "data": {"conversationHistory": [history_entry(is_error)]},
    })
}

/// A caller over HTTP or MCP, and a scheduler with prepared reads.
pub struct Reader(pub Host);

impl Reader {
    pub fn new(reads: impl IntoIterator<Item = Read>) -> Self {
        Self(Host::of(Echo::named(AGENT)).reading(reads))
    }

    pub fn of(state: Value) -> Self {
        Self::new([Read::State(state)])
    }

    pub async fn send(&self, request: HttpRequest) -> HttpReply {
        let reply = self.0.run(AGENT, &request).await;
        let signal = self.0.signal();
        assert_eq!(signal.entity.name(), format!("dafx-{AGENT}"));
        assert_eq!(signal.operation, "run");
        assert_eq!(signal.input.unwrap()["message"], "question");
        reply
    }

    pub async fn json(&self) -> (u16, Value) {
        let reply = self.send(request(false)).await;
        assert_eq!(reply.content_type, "application/json");
        (
            reply.status.as_u16(),
            serde_json::from_str(&reply.body).unwrap(),
        )
    }

    pub async fn text(&self) -> HttpReply {
        self.send(request(true)).await
    }

    pub async fn tool(&self) -> Result<String> {
        let arguments = json!({"query": "question", "sessionId": SESSION});
        self.0.tool(AGENT, &json!({"arguments": arguments})).await
    }
}

pub fn request(is_text: bool) -> HttpRequest {
    let kind = if is_text {
        "text/plain"
    } else {
        "application/json"
    };
    let body = json!({"message": "question", "session_id": SESSION}).to_string();
    let body = if is_text { "question".to_owned() } else { body };
    HttpRequest::new(
        Method::POST,
        "https://example.test/api/agents/shared-consumer/run",
    )
    .with_header("Content-Type", kind)
    .with_header("Accept", kind)
    .with_query("session_id", SESSION)
    .with_query("correlationId", CORRELATION)
    .with_body(body)
}

/// Each field with two names has one value.
#[track_caller]
pub fn check_names(body: &Value) {
    for (name, old_name) in [
        ("sessionId", "session_id"),
        ("correlationId", "correlation_id"),
        ("messageCount", "message_count"),
        ("agentResponse", "agent_response"),
        ("errorCode", "error_code"),
    ] {
        assert_eq!(body.get(name), body.get(old_name), "{name}");
    }
    assert_eq!(body["sessionId"], SESSION);
    assert_eq!(body["correlationId"], CORRELATION);
}
