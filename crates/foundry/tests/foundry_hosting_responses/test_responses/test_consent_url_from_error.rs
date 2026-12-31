//! Which failures of a toolbox a person can remove.

use agent_framework_core::types::Error;
use agent_framework_foundry::toolbox::{ConsentNeeded, ConsentOrigins, consent_requests};
use serde_json::{Value, json};

use crate::support::call;
use crate::toolboxes::{NEEDS_CONSENT, Remote, of};

const LINK: &str = "https://example.com/consent";

/// The error of a toolbox whose server fails like this.
async fn error_of(code: i64, message: &str) -> Error {
    let remote = Remote::start().await;
    remote.fail("tools/call", code, message);
    let toolbox = remote.builder().consent_origins(ConsentOrigins::any());
    let toolbox = toolbox.build().unwrap();
    let error = call(&toolbox, "get_weather", &of("ann", "1")).await;
    error.unwrap_err()
}

fn needs(error: &Error) -> Option<Vec<(&str, &str)>> {
    let needs = ConsentNeeded::of(error)?.needs().iter();
    Some(
        needs
            .map(|need| (need.source.as_str(), need.link.as_str()))
            .collect(),
    )
}

fn listed(errors: &[Value]) -> String {
    format!("tools/call failed {}", json!({"errors": errors}))
}

fn consent(name: &str, kind: &str) -> Value {
    json!({"name": name, "type": kind, "error": {"code": "CONSENT_REQUIRED", "message": LINK}})
}

#[tokio::test]
async fn test_returns_consent_url_when_inner_arg_is_consent_mcp_error() {
    let error = error_of(NEEDS_CONSENT, &listed(&[consent("my-tool", "mcp")])).await;
    assert_eq!(needs(&error), Some(vec![("my-tool", LINK)]));
}

#[tokio::test]
async fn test_returns_consent_url_for_a2a_preview_source() {
    let error = error_of(NEEDS_CONSENT, &listed(&[consent("work-iq", "a2a_preview")])).await;
    assert_eq!(needs(&error), Some(vec![("work-iq", LINK)]));
}

#[tokio::test]
async fn test_returns_none_for_mixed_consent_errors() {
    let others = [
        json!({"type": "mcp", "error": {"code": "INTERNAL_ERROR", "message": "Upstream failure"}}),
        json!({"type": "other", "error": {"code": "CONSENT_REQUIRED", "message": LINK}}),
        Value::Null,
        json!({"type": "mcp", "error": null}),
        json!({"type": "mcp", "error": {"code": "CONSENT_REQUIRED", "message": 42}}),
        consent("", "mcp"),
    ];
    for other in others {
        for errors in [
            [consent("learn", "mcp"), other.clone()],
            [other.clone(), consent("learn", "mcp")],
        ] {
            let error = error_of(NEEDS_CONSENT, &listed(&errors)).await;
            assert_eq!(needs(&error), None, "{errors:?}");
            assert_eq!(consent_requests(&error), None);
        }
    }
}

#[test]
fn test_returns_none_when_no_mcp_error_in_args() {
    assert_eq!(consent_requests(&Error::other("boom")), None);
}

#[tokio::test]
async fn test_returns_none_when_mcp_error_has_different_code() {
    let error = error_of(-32000, "some other error").await;
    assert_eq!(consent_requests(&error), None);
}

#[tokio::test]
async fn test_returns_none_for_unstructured_bare_mcp_error() {
    let error = error_of(NEEDS_CONSENT, "https://x").await;
    assert_eq!(consent_requests(&error), None);
    assert!(!error.message().contains("https://x"));
}

#[tokio::test]
async fn test_returns_none_when_message_has_no_json() {
    let error = error_of(NEEDS_CONSENT, "no json here").await;
    assert_eq!(consent_requests(&error), None);
}
