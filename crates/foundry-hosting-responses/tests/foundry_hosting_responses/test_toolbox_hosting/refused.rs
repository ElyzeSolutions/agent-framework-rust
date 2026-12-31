//! Errors that are no request for a consent, and consents that the caller does not get.

use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting_responses::HistorySource;
use serde_json::json;

use super::model::{Model, Settles};
use super::servers::{Guarded, LINK, TOOLS, assert_status, links, results};
use super::ways;
use crate::support::Caller;
use crate::toolboxes::{NEEDS_CONSENT, failure};

#[tokio::test]
async fn test_toolbox_oauth_consent_rejects_unstored_requests() {
    for (is_stream, history) in ways() {
        let toolbox = Guarded::start().await;
        let model = Model::new(&TOOLS);
        let (caller, sessions) = toolbox.caller(&model, history);
        let more = json!({"store": false});
        let response = caller.say_with("Run the tools", is_stream, more).await;
        response.assert_wrong("requires store=true");
        assert_eq!(links(&response), [""; 0]);
        assert!(sessions.get(&response.id()).is_none());
        assert!(!model.is_chained());
        let stored = caller.get(&format!("/responses/{}", response.id())).await;
        assert_eq!(stored.status, 404);
    }
}

#[tokio::test]
async fn test_toolbox_oauth_consent_reconciliation_failure_is_not_an_incomplete_response() {
    for is_stream in [false, true] {
        for settles in [Settles::Fails, Settles::Calls] {
            let toolbox = Guarded::start().await;
            let model = Model::with(&TOOLS, settles);
            let history = HistorySource::InferenceService;
            let (caller, sessions) = toolbox.caller(&model, history);
            let response = caller.say("Run the tools", is_stream).await;
            assert_status(&response, "failed");
            assert!(!response.body.contains("oauth_consent_request"));
            assert_eq!(model.requests().len(), 2);
            assert_eq!(toolbox.calls(), TOOLS);
            if settles == Settles::Calls {
                let saved = sessions.get(&response.id()).unwrap();
                assert_eq!(saved.service_id(), Some("resp_model_2".into()));
            }
        }
    }
}

#[tokio::test]
async fn test_toolbox_oauth_consent_does_not_classify_unvalidated_errors() {
    let script = json!({"errors": [
        {"type": "mcp", "error": {"code": "CONSENT_REQUIRED", "message": "javascript:x"}},
    ]});
    for (code, message) in [
        (-32000, "ordinary tool failure"),
        (
            NEEDS_CONSENT,
            "https://test.consent.azure-apihub.net/unstructured",
        ),
        (NEEDS_CONSENT, r#"{"errors": {}}"#),
        (
            NEEDS_CONSENT,
            r#"{"errors": [null, 1, {"type": "mcp", "error": null}]}"#,
        ),
        (
            NEEDS_CONSENT,
            r#"{"errors": [{"type": "mcp", "error": {"code": "OTHER"}}]}"#,
        ),
        (NEEDS_CONSENT, script.to_string().as_str()),
    ] {
        let toolbox = Guarded::failing(code, message.to_owned()).await;
        let (caller, _) = toolbox.caller(&Model::new(&TOOLS), HistorySource::Host);
        let response = caller.say("Run the tools", false).await;
        response.complete();
        assert_eq!(links(&response), [""; 0]);
        assert_eq!(toolbox.calls().len(), 3);
    }
}

#[tokio::test]
async fn test_toolbox_mixed_consent_errors_remain_function_failures() {
    for (is_stream, history) in ways() {
        let message = failure(&[
            ("learn", "CONSENT_REQUIRED", LINK),
            ("calendar", "INTERNAL_ERROR", "Upstream failure"),
        ]);
        let toolbox = Guarded::failing(NEEDS_CONSENT, message).await;
        let model = Model::new(&TOOLS);
        let (caller, _) = toolbox.caller(&model, history);
        let response = caller.say("Run the tools", is_stream).await;
        response.complete();
        assert!(!response.body.contains("oauth_consent_request"));
        let results = results(&response);
        assert_eq!(results.len(), 3);
        assert_eq!([&results[0], &results[2]], ["search-result"; 2]);
        assert!(results[1].starts_with("Error:"), "{results:?}");
        assert!(!results[1].contains("OAuth consent is required"));
        assert!(!response.body.contains(LINK));
        assert_eq!(toolbox.calls(), TOOLS);
        let requests = model.requests();
        assert_eq!(requests.len(), 2);
        assert_ne!(requests[1]["tool_choice"], "none");
        model.assert_clean();
    }
}

#[tokio::test]
async fn test_toolbox_oauth_consent_origin_allowlist_is_enforced() {
    let toolbox = Guarded::start().await;
    let (host, _) = toolbox.host(&Model::new(&TOOLS), HistorySource::Host);
    let origins = ConsentOrigins::only(["https://other.example.com"]).unwrap();
    let caller = Caller::local(host.consent_origins(origins));
    let response = caller.say("Run the tools", false).await;
    assert_status(&response, "failed");
    assert_eq!(links(&response), [""; 0]);
    assert!(!response.body.contains(LINK));
}
