//! A `call_id` that a provider used for a call of the host and for a guarded call.
//!
//! In Python most of these runs have no session and switch the check of answers off. Rust cannot switch it off, so the session holds
//! the request here.

use agent_framework_core::Session;
use agent_framework_core::types::{Content, Message};

use super::stateless::{approval, host, tools};
use super::{assistant, exchange, host_result, record, resume, seen, user, yes};

/// Runs a conversation with a yes for these requests. Each of them runs once. The answer is what the model got.
async fn settle(requests: &[Content], messages: Vec<Message>) -> Vec<String> {
    let (tools, calls) = tools();
    let session = Session::new();
    record(&session, requests);
    let (client, answer) = resume(&tools, &session, messages).await;
    assert_eq!(answer.response.text(), super::DONE);
    assert_eq!(seen(&calls).len(), requests.len());
    assert_eq!(client.calls(), 1);
    exchange(&client)
}

fn shared_result() -> Content {
    host_result(Some("host-occurrence"), "shared", "host result")
}

#[tokio::test]
async fn test_stateless_separated_pauses_with_reused_call_id_are_order_independent() {
    let request = approval("approval-occurrence", "shared");
    for is_approval_first in [true, false] {
        let mut answers = vec![yes(&request), shared_result()];
        if !is_approval_first {
            answers.reverse();
        }
        let messages = vec![
            assistant(vec![request.clone()]),
            Message::user("unrelated follow-up"),
            assistant(vec![host("host-occurrence", "shared")]),
            user(answers),
        ];
        let expected = [
            "approval_func()",
            "approval_func result",
            "host_func()",
            "host result",
        ];
        assert_eq!(
            settle(std::slice::from_ref(&request), messages).await,
            expected
        );
    }
}

#[tokio::test]
async fn test_exact_older_host_result_does_not_consume_newer_reused_call_approval() {
    let request = approval("approval-occurrence", "shared");
    for is_approval_first in [true, false] {
        let mut answers = vec![yes(&request), shared_result()];
        if !is_approval_first {
            answers.reverse();
        }
        let messages = vec![
            assistant(vec![host("host-occurrence", "shared")]),
            Message::user("unrelated follow-up"),
            assistant(vec![request.clone()]),
            user(answers),
        ];
        let expected = [
            "host_func()",
            "host result",
            "approval_func()",
            "approval_func result",
        ];
        assert_eq!(
            settle(std::slice::from_ref(&request), messages).await,
            expected
        );
    }
}

#[tokio::test]
async fn test_historical_stateless_host_result_does_not_capture_later_reused_call_approval() {
    let request = approval("approval-occurrence", "shared");
    let old = host_result(Some("old-host-occurrence"), "shared", "old host result");
    let messages = vec![
        assistant(vec![host("old-host-occurrence", "shared")]),
        user(vec![old]),
        assistant(vec![request.clone()]),
        user(vec![yes(&request)]),
    ];
    let expected = [
        "host_func()",
        "old host result",
        "approval_func()",
        "approval_func result",
    ];
    assert_eq!(settle(&[request], messages).await, expected);
}

#[tokio::test]
async fn test_excluded_host_result_closes_own_occurrence_before_reused_call_approval() {
    let earlier = approval("earlier-occurrence", "earlier");
    let later = approval("later-occurrence", "shared");
    let messages = vec![
        assistant(vec![earlier.clone()]),
        user(vec![yes(&earlier)]),
        assistant(vec![host("host-occurrence", "shared")]),
        user(vec![shared_result()]),
        assistant(vec![later.clone()]),
        user(vec![yes(&later)]),
    ];
    let expected = [
        "approval_func()",
        "approval_func result",
        "host_func()",
        "host result",
        "approval_func()",
        "approval_func result",
    ];
    assert_eq!(settle(&[earlier, later], messages).await, expected);
}

#[tokio::test]
async fn test_id_bearing_result_for_idless_host_request_does_not_consume_approval() {
    let request = approval("approval-occurrence", "shared");
    let mut call = host("unused", "shared");
    call.as_function_call_mut().unwrap().id = None;
    let result = host_result(Some("host-result-occurrence"), "shared", "host result");
    let messages = vec![
        assistant(vec![request.clone()]),
        Message::user("unrelated follow-up"),
        assistant(vec![call]),
        user(vec![yes(&request), result]),
    ];
    let expected = [
        "approval_func()",
        "approval_func result",
        "host_func()",
        "host result",
    ];
    assert_eq!(settle(&[request], messages).await, expected);
}
