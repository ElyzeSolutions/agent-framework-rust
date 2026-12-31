//! A conversation without a session that has a call for a person and a call for the host.

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_testkit::{FakeClient, Played, in_time, say};
use serde_json::json;

use super::{
    DONE, Seen, alone, assistant, exchange, for_host, from_tool, guarded, host_result, host_tool,
    is_idle, local_call, request_for, user, yes,
};

/// The two tools of these tests, and the calls of the guarded one.
pub(super) fn tools() -> ([Tool; 2], Seen) {
    let (tool, calls) = guarded("approval_func");
    ([tool, host_tool("host_func")], calls)
}

/// A request of the guarded tool.
pub(super) fn approval(id: &str, call_id: &str) -> Content {
    request_for(&local_call(id, call_id, "approval_func", json!({})))
}

/// A call that the caller must run.
pub(super) fn host(id: &str, call_id: &str) -> Content {
    for_host(local_call(id, call_id, "host_func", json!({})))
}

fn is_incomplete(played: &Played) -> bool {
    let Err(error) = &played.end else {
        return false;
    };
    let text =
        "A mixed function-call batch requires responses for every approval and Host-owned request";
    error.kind() == ErrorKind::AgentInvalidRequest && error.to_string().contains(text)
}

/// Runs a conversation that has an answer for each call. Nothing runs again.
async fn assert_inert(messages: Vec<Message>) {
    let (tools, calls) = tools();
    let client = FakeClient::new([say("later response")]);
    let played = alone(&client, &tools, messages, false).await;
    assert_eq!(played.response().text(), "later response");
    assert!(is_idle(&calls));
    assert_eq!(client.calls(), 1);
}

/// Runs a conversation with a missing answer. Nothing runs, and the model gets nothing.
async fn assert_incomplete(messages: Vec<Message>) {
    let (tools, calls) = tools();
    let client = FakeClient::new([say("unused")]);
    let played = alone(&client, &tools, messages, false).await;
    assert!(is_incomplete(&played));
    assert!(is_idle(&calls));
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_stateless_split_mixed_batch_rejects_incomplete_replay_before_execution() {
    let request = approval("approval-occurrence", "approval");
    for replay in [Content::text("unrelated follow-up"), yes(&request)] {
        assert_incomplete(vec![
            assistant(vec![request.clone()]),
            from_tool(vec![Content::text("provider metadata")]),
            assistant(vec![host("host-occurrence", "host")]),
            user(vec![replay]),
        ])
        .await;
    }
}

#[tokio::test]
async fn test_stateless_mixed_batch_across_non_user_message_roles_requires_complete_responses() {
    let request = approval("approval-occurrence", "approval");
    for role in [Role::ASSISTANT, Role::TOOL] {
        let messages = |answers| {
            vec![
                assistant(vec![request.clone()]),
                Message::new(role.clone(), vec![Content::text("provider metadata")]),
                assistant(vec![host("host-occurrence", "host")]),
                user(answers),
            ]
        };
        assert_incomplete(messages(vec![yes(&request)])).await;

        // Only a session can release the call, so this half has one.
        let (tools, calls) = tools();
        let session = agent_framework_core::Session::new();
        super::record(&session, std::slice::from_ref(&request));
        let result = host_result(Some("host-occurrence"), "host", "host result");
        let input = messages(vec![result, yes(&request)]);
        let (client, _) = super::resume(&tools, &session, input).await;
        assert_eq!(super::seen(&calls).len(), 1);
        let expected = [
            "approval_func()",
            "approval_func result",
            "host_func()",
            "host result",
        ];
        assert_eq!(exchange(&client), expected);
    }
}

#[tokio::test]
async fn test_stateless_abandoned_approval_does_not_join_later_host_request() {
    let (tools, calls) = tools();
    let client = FakeClient::new([say(DONE)]);
    let messages = vec![
        assistant(vec![approval("approval-occurrence", "approval")]),
        Message::user("unrelated follow-up"),
        assistant(vec![host("host-occurrence", "host")]),
        user(vec![host_result(
            Some("host-occurrence"),
            "host",
            "host result",
        )]),
    ];
    let played = alone(&client, &tools, messages, false).await;
    assert_eq!(played.response().text(), DONE);
    assert!(is_idle(&calls));
    assert_eq!(client.calls(), 1);
    assert_eq!(exchange(&client), ["host_func()", "host result"]);
}

#[tokio::test]
async fn test_later_standalone_request_does_not_hide_incomplete_stateless_mixed_batch() {
    let request = approval("approval-occurrence", "approval");
    assert_incomplete(vec![
        Message::user("run mixed"),
        assistant(vec![request.clone(), host("host-occurrence", "host")]),
        user(vec![yes(&request)]),
        assistant(vec![approval("later-occurrence", "later")]),
        Message::user("unrelated follow-up"),
    ])
    .await;
}

#[tokio::test]
async fn test_later_idless_host_result_does_not_complete_older_stateless_mixed_batch() {
    let request = approval("approval-occurrence", "approval");
    assert_incomplete(vec![
        assistant(vec![
            request.clone(),
            host("older-host-occurrence", "shared"),
        ]),
        user(vec![yes(&request)]),
        assistant(vec![host("later-host-occurrence", "shared")]),
        user(vec![host_result(None, "shared", "later host result")]),
    ])
    .await;
}

#[tokio::test]
async fn test_completed_approval_result_is_not_claimed_by_older_stateless_host_request() {
    let request = approval("approval-occurrence", "shared");
    assert_inert(vec![
        assistant(vec![host("older-host-occurrence", "shared")]),
        Message::user("unrelated follow-up"),
        assistant(vec![request.clone()]),
        user(vec![yes(&request)]),
        from_tool(vec![host_result(None, "shared", "approved")]),
        assistant(vec![Content::text(DONE)]),
        Message::user("later"),
    ])
    .await;
}

#[tokio::test]
async fn test_ambiguous_later_host_result_does_not_complete_older_stateless_mixed_batch() {
    let request = approval("approval-occurrence", "approval");
    assert_incomplete(vec![
        assistant(vec![
            request.clone(),
            host("older-host-occurrence", "shared"),
        ]),
        user(vec![yes(&request)]),
        assistant(vec![
            host("later-host-occurrence-0", "shared"),
            host("later-host-occurrence-1", "shared"),
        ]),
        user(vec![host_result(None, "shared", "later host result")]),
    ])
    .await;
}

#[tokio::test]
async fn test_stateless_pause_response_ownership_scans_contents_linearly() {
    // Work that grows with the square of this number would run out of time.
    let mut messages = Vec::new();
    for index in 0..40_000 {
        let (id, call_id) = (format!("host-occurrence-{index}"), format!("host-{index}"));
        messages.push(assistant(vec![host(&id, &call_id)]));
        let result = host_result(Some(&id), &call_id, "host result");
        messages.push(user(vec![result]));
    }
    // Without an approval there is nothing to look at.
    let old = approval("old-occurrence", "old");
    messages.push(assistant(vec![old.clone()]));
    messages.push(user(vec![yes(&old)]));
    messages.push(from_tool(vec![host_result(
        Some("old-occurrence"),
        "old",
        "old result",
    )]));
    in_time(Box::pin(assert_inert(messages))).await;
}

#[tokio::test]
async fn test_completed_split_stateless_mixed_batch_is_inert_on_later_turn() {
    let request = approval("approval-occurrence", "approval");
    let result = host_result(Some("host-occurrence"), "host", "host result");
    assert_inert(vec![
        Message::user("run mixed"),
        assistant(vec![request.clone()]),
        from_tool(vec![Content::text("provider metadata")]),
        assistant(vec![host("host-occurrence", "host")]),
        user(vec![yes(&request), result]),
        from_tool(vec![host_result(None, "approval", "approved")]),
        assistant(vec![Content::text(DONE)]),
        Message::user("later"),
    ])
    .await;
}

/// A complete batch in which both calls have the same `call_id`.
fn completed(host_result: Content, result: Content) -> Vec<Message> {
    let request = approval("approval-occurrence", "shared");
    vec![
        assistant(vec![request.clone(), host("host-occurrence", "shared")]),
        user(vec![yes(&request), host_result]),
        from_tool(vec![result]),
        assistant(vec![Content::text(DONE)]),
        Message::user("later"),
    ]
}

#[tokio::test]
async fn test_completed_stateless_mixed_batch_with_reused_call_id_is_inert() {
    let result = host_result(Some("host-occurrence"), "shared", "host result");
    assert_inert(completed(result, host_result(None, "shared", "approved"))).await;
}

#[tokio::test]
async fn test_equal_idless_terminal_result_does_not_reexecute_completed_stateless_mixed_approval() {
    let result = || host_result(None, "shared", "same result");
    assert_inert(completed(result(), result())).await;
}

#[tokio::test]
async fn test_stateless_mixed_batch_rejects_conflicting_identified_host_results() {
    let request = approval("approval-occurrence", "approval");
    let result = |text| host_result(Some("host-occurrence"), "host", text);
    let messages = vec![
        assistant(vec![request.clone(), host("host-occurrence", "host")]),
        user(vec![
            yes(&request),
            result("first result"),
            result("conflicting result"),
        ]),
    ];
    let (tools, calls) = tools();
    let client = FakeClient::new([say("unused")]);
    let played = alone(&client, &tools, messages, false).await;
    let error = played.end.unwrap_err().to_string();
    let expected = "Conflicting response for mixed pause occurrence 'host-occurrence'";
    assert!(error.contains(expected), "{error}");
    assert!(is_idle(&calls));
}
