//! A tool that needs a consent on a page. The other tools of the same answer run, and the person continues after the consent.

use agent_framework_foundry_hosting_responses::{BackgroundSource, HistorySource};
use serde_json::json;

use super::model::Model;
use super::servers::{
    Guarded, LATER, LINK, PROTECTED, TOOLS, assert_status, assert_waits, call_ids, items, links,
    results,
};
use super::ways;
use crate::support::Caller;
use crate::support::approvals::By;
use crate::support::models::kept;
use crate::toolboxes::{NEEDS_CONSENT, failure};

async fn assert_continues(is_stream: bool, history: HistorySource, by: By) {
    let toolbox = Guarded::start().await;
    let model = Model::new(&TOOLS);
    let (caller, sessions) = toolbox.caller(&model, history);
    let more = by.start();
    let first = caller.say_with("Run the tools", is_stream, more).await;
    assert_status(&first, "incomplete");
    assert_eq!(links(&first), [LINK]);
    let calls = items(&first, "function_call");
    assert_eq!(calls.len(), 3);
    let outputs = items(&first, "function_call_output");
    assert_eq!(call_ids(&outputs), call_ids(&calls));
    assert_waits(&results(&first));
    assert_eq!(toolbox.calls(), TOOLS);
    assert!(!first.body.contains("hidden settlement reply"));

    let saved = sessions.get(&by.session(&first)).unwrap();
    let requests = model.requests();
    if history == HistorySource::InferenceService {
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1]["tool_choice"], "none");
        let input = requests[1]["input"].as_array().unwrap();
        assert_eq!(crate::support::types(input), ["function_call_output"; 3]);
        assert_eq!(input[0]["output"], "search-result");
        assert_eq!(input[2]["output"], "search-result");
        assert_eq!(saved.service_id(), Some("resp_model_2".into()));
        let usage = &first.answer()["usage"];
        assert_eq!(usage["input_tokens"], 10);
        assert_eq!(usage["output_tokens"], 4);
    } else {
        assert_eq!(requests.len(), 1);
        assert_eq!(saved.service_id(), None);
    }

    toolbox.authorize();
    let text = "I have signed in. Continue.";
    let second = caller.say_with(text, is_stream, by.next(&first)).await;
    second.complete();
    assert_eq!(links(&second), [""; 0]);
    assert_eq!(toolbox.calls(), [TOOLS.as_slice(), &[PROTECTED]].concat());
    model.assert_clean();
}

#[tokio::test]
async fn test_toolbox_oauth_consent_pairs_results_and_continues() {
    for (is_stream, history) in ways() {
        for by in By::ALL {
            assert_continues(is_stream, history, by).await;
        }
    }
}

#[tokio::test]
async fn test_toolbox_oauth_consent_allows_an_internally_queued_mcp_dispatch() {
    for (is_stream, history) in ways() {
        let toolbox = Guarded::start().await;
        let model = Model::new(&[PROTECTED, LATER]);
        // The call without a consent has its answer only after the other one began.
        let gate = toolbox.remote.hold("tools/call");
        let agent = toolbox.agent(&model);
        let agent = agent.tool_loop(|config| config.is_parallel = true);
        let (host, _) = kept(agent.build().unwrap(), history);
        let caller = Caller::local(host);
        let both = async {
            gate.arrival().await;
            gate.arrival().await;
            gate.open();
        };
        let (response, ()) = tokio::join!(caller.say("Run the tools", is_stream), both);
        assert_status(&response, "incomplete");
        let mut calls = toolbox.calls();
        calls.sort();
        assert_eq!(calls, [LATER, PROTECTED]);
        let results = results(&response);
        assert_eq!(results.len(), 2);
        assert_eq!(results[1], "search-result");
    }
}

#[tokio::test]
async fn test_toolbox_oauth_consent_background_run_reconciles_in_foreground() {
    let toolbox = Guarded::start().await;
    let model = Model::new(&TOOLS);
    let (host, _) = toolbox.host(&model, HistorySource::InferenceService);
    let caller = Caller::local(host.background(BackgroundSource::InferenceService));
    let more = json!({"background": true, "store": true});
    let first = caller.say_with("Run the tools", false, more).await;
    let answer = caller.until_done(&first.id()).await;
    assert_eq!(answer["status"], "incomplete", "{answer}");
    let output = answer["output"].as_array().unwrap();
    assert!(
        output
            .iter()
            .any(|item| item["type"] == "oauth_consent_request")
    );
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["background"], true);
    assert_ne!(requests[1]["background"], true);
    assert_eq!(requests[1]["tool_choice"], "none");
    let input = requests[1]["input"].as_array().unwrap();
    assert_eq!(crate::support::types(input), ["function_call_output"; 3]);
}

#[tokio::test]
async fn test_toolbox_oauth_consent_collects_requests_and_preserves_sibling_results() {
    let second = "https://calendar.consent.azure-apihub.net/authorize";
    for (is_stream, history) in ways() {
        let message = failure(&[
            ("learn", "CONSENT_REQUIRED", LINK),
            ("calendar", "CONSENT_REQUIRED", second),
        ]);
        let toolbox = Guarded::failing(NEEDS_CONSENT, message).await;
        let (caller, _) = toolbox.caller(&Model::new(&TOOLS), history);
        let response = caller.say("Run the tools", is_stream).await;
        assert_status(&response, "incomplete");
        assert_eq!(links(&response), [LINK, second]);
        assert_waits(&results(&response));
        assert_eq!(toolbox.calls(), TOOLS);
    }
}
