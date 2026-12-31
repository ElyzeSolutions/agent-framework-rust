//! `ToolboxConsentParserTests.cs`: which failures of a toolbox ask for a consent, and what an error shows.

use agent_framework_core::types::Error;
use agent_framework_foundry::toolbox::{ConsentNeeded, ConsentOrigins};

use crate::toolboxes::{Remote, everything, failure, of};

/// The error of a toolbox `weather` whose server cannot list its tools for this reason. Each `https` page is allowed.
async fn error_of(message: &str) -> Error {
    let remote = Remote::start().await;
    remote.fail("tools/list", -32603, message);
    let toolbox = remote.builder().consent_origins(ConsentOrigins::any());
    let toolbox = toolbox.build().unwrap();
    toolbox.tools(&of("ann", "1"), None).await.unwrap_err()
}

/// The sources and the links of the consents. `None`: the failure is no question for a person.
async fn needs(message: &str) -> Option<Vec<(String, String)>> {
    let error = error_of(message).await;
    let needs = ConsentNeeded::of(&error)?.needs().iter();
    Some(
        needs
            .map(|need| (need.source.clone(), need.link.clone()))
            .collect(),
    )
}

fn pair(source: &str, link: &str) -> (String, String) {
    (source.to_owned(), link.to_owned())
}

#[tokio::test]
async fn try_parse_consent_required_single_consent_error_returns_true_with_url_and_tool_name() {
    let link = "https://login.example.com/consent?data=abc";
    let error = error_of(&failure(&[("send_email", "CONSENT_REQUIRED", link)])).await;
    let consent = ConsentNeeded::of(&error).unwrap();
    assert_eq!(consent.toolbox(), "weather");
    let need = &consent.needs()[0];
    assert_eq!((&*need.source, &*need.link), ("send_email", link));
    assert_eq!(consent.needs().len(), 1);
    // Neither the error nor `Debug` shows the page.
    let shown = format!("{}\n{consent:?}\n{need:?}", everything(&error));
    assert!(!shown.contains("login.example.com"), "{shown}");
}

#[tokio::test]
async fn try_parse_consent_required_is_source_type_agnostic_returns_true() {
    let link = "https://consent.example/login?data=xyz";
    for kind in ["mcp", "a2a_preview", "some_future_source"] {
        let message = failure(&[("work-iq", "CONSENT_REQUIRED", link)]);
        let message = message.replace("\"type\":\"mcp\"", &format!("\"type\":\"{kind}\""));
        assert!(message.contains(kind));
        assert_eq!(needs(&message).await.unwrap(), [pair("work-iq", link)]);
    }
}

#[tokio::test]
async fn try_parse_consent_required_multiple_consent_errors_returns_all() {
    let message = failure(&[
        ("send_email", "CONSENT_REQUIRED", "https://consent/a"),
        ("read_calendar", "CONSENT_REQUIRED", "https://consent/b"),
    ]);
    let expected = [
        pair("send_email", "https://consent/a"),
        pair("read_calendar", "https://consent/b"),
    ];
    assert_eq!(needs(&message).await.unwrap(), expected);
}

#[tokio::test]
async fn try_parse_consent_required_mixed_with_non_consent_error_returns_false() {
    let message = failure(&[
        ("send_email", "CONSENT_REQUIRED", "https://consent/a"),
        ("broken", "INTERNAL_ERROR", "boom"),
    ]);
    assert_eq!(needs(&message).await, None);
}

#[tokio::test]
async fn try_parse_consent_required_no_json_payload_returns_false() {
    assert_eq!(needs("connection refused").await, None);
}

#[tokio::test]
async fn try_parse_consent_required_code_present_but_malformed_json_returns_false() {
    let message = "tools/list failed CONSENT_REQUIRED {\"errors\":[ not valid json";
    assert_eq!(needs(message).await, None);
}

#[tokio::test]
async fn try_parse_consent_required_consent_error_without_url_returns_false() {
    let message = failure(&[("send_email", "CONSENT_REQUIRED", "")]);
    assert_eq!(needs(&message).await, None);
}

#[tokio::test]
async fn try_parse_consent_required_missing_tool_name_falls_back_to_toolbox_name() {
    let message = r#"failed {"errors":[{"type":"mcp","error":{"code":"CONSENT_REQUIRED","message":"https://consent/x"}}]}"#;
    let expected = [pair("weather", "https://consent/x")];
    assert_eq!(needs(message).await.unwrap(), expected);
}

#[tokio::test]
async fn try_parse_consent_required_payload_does_not_match_failure_shape_returns_false() {
    for payload in [
        r#"{"errors":["CONSENT_REQUIRED"]}"#,
        r#"{"errors":[null,{"name":"a","error":{"code":"CONSENT_REQUIRED","message":"https://consent/a"}}]}"#,
        r#"{"errors":[{"name":"a","error":"CONSENT_REQUIRED"}]}"#,
        r#"{"errors":[{"name":"a","error":{"code":"CONSENT_REQUIRED","message":5}}]}"#,
        r#"{"errors":[{"name":5,"error":{"code":"CONSENT_REQUIRED","message":"https://consent/a"}}]}"#,
        r#"{"errors":[],"x":"CONSENT_REQUIRED"}"#,
    ] {
        let message = format!("tools/list failed {payload}");
        assert_eq!(needs(&message).await, None, "{payload}");
    }
}

#[tokio::test]
async fn try_parse_consent_required_null_or_empty_message_returns_false() {
    assert_eq!(needs("").await, None);
}

#[tokio::test]
async fn try_describe_consent_failure_failure_without_consent_returns_false() {
    let error = error_of("Connection refused.").await;
    assert!(everything(&error).contains("Connection refused."));
}

#[tokio::test]
async fn try_describe_consent_failure_value_is_not_an_identifier_replaces_it() {
    let link = "https://consent.example/login?data=xyz";
    let message = format!(
        r#"failed {{"errors":[{{"name":"{link}","error":{{"code":"CONSENT_REQUIRED","message":"{link}"}}}},{{"name":"search","error":{{"message":"Upstream failed."}}}}]}}"#
    );
    let shown = everything(&error_of(&message).await);
    let expected = "Failed tool sources: unknown (CONSENT_REQUIRED), search (unknown).";
    assert!(shown.contains(expected), "{shown}");
    assert!(!shown.contains("consent.example"), "{shown}");
    assert!(!shown.contains("Upstream"), "{shown}");
}

#[tokio::test]
async fn try_describe_consent_failure_payload_does_not_match_failure_shape_omits_consent_link() {
    for payload in [
        r#"{"errors":[null,{"name":"a","error":{"code":"CONSENT_REQUIRED","message":"https://consent.example/a"}}]}"#,
        r#"{"errors":[{"name":"a","error":"CONSENT_REQUIRED https://consent.example/a"}]}"#,
    ] {
        let shown = everything(&error_of(&format!("failed {payload}")).await);
        assert!(shown.contains("sources: unreadable."), "{shown}");
        assert!(!shown.contains("consent.example"), "{shown}");
    }
}
