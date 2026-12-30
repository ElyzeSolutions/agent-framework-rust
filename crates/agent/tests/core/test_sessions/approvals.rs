//! Questions about approvals that are answered already.

use agent_framework_agent::remove_finished_approvals;
use agent_framework_core::types::{Content, ContentKind, FunctionCall, Message, Role};

use crate::support::assistant;

fn answer(contents: &[&Content]) -> Message {
    Message::new(Role::ASSISTANT, contents.iter().copied().cloned().collect())
}

fn decision(content: &Content) -> Message {
    Message::new(Role::USER, vec![content.clone()])
}

fn result(call_id: &str, text: &str) -> Message {
    Message::tool(vec![Content::function_result(call_id, text)])
}

fn approve(request: &Content) -> Content {
    request.to_approval_response(true).unwrap()
}

/// A call, and the question about it.
fn asked(call_id: &str, request_id: &str) -> (Content, Content) {
    let call = Content::function_call(call_id, "guarded", "{}");
    let request = Content::approval_request(request_id, call.clone());
    (call, request)
}

fn contents(messages: Vec<Message>) -> Vec<Content> {
    let contents = messages.into_iter().map(|message| message.contents);
    contents.flatten().collect()
}

fn controls(messages: Vec<Message>) -> Vec<Content> {
    let mut contents = contents(messages);
    contents.retain(|content| {
        matches!(
            content.kind,
            ContentKind::ApprovalRequest(_) | ContentKind::ApprovalResponse(_)
        )
    });
    contents
}

const RESULTS: [&str; 3] = [
    "done",
    "before [APPROVAL_PENDING] after",
    "[APPROVAL_PENDING]",
];

#[test]
fn test_filter_approval_controls_resolves_history_once_only_when_needed() {
    let mut ordinary = assistant("first");
    ordinary.contents.push("second".into());
    let mut history = vec![ordinary.clone(), Message::new(Role::USER, vec![])];
    assert_eq!(
        remove_finished_approvals(history.clone()),
        [ordinary.clone()]
    );

    let mut call = FunctionCall::new("call", "lookup", "{}");
    call.id = Some("occurrence".to_owned());
    let call = Content::from(call);
    let request = Content::approval_request("occurrence", call.clone());
    let done = result("call", "done");
    history.extend([
        answer(&[&call, &request]),
        decision(&approve(&request)),
        done.clone(),
    ]);
    let left = remove_finished_approvals(history);
    let left: Vec<_> = left.into_iter().map(|message| message.contents).collect();
    assert_eq!(left, [ordinary.contents, vec![call], done.contents]);
}

#[test]
fn test_filter_approval_controls_preserves_only_unresolved_occurrences() {
    let (local_call, local_request) = asked("local", "local_approval");
    let mut hosted_call = FunctionCall::new("hosted", "hosted_tool", "{}");
    hosted_call.hosted = true;
    let hosted_request = Content::approval_request("hosted_approval", hosted_call);
    let (resolved_call, resolved_request) = asked("resolved", "resolved_approval");
    let done = result("resolved", "done");

    let left = remove_finished_approvals(vec![
        answer(&[&local_call, &local_request]),
        answer(&[&hosted_request]),
        answer(&[&resolved_call, &resolved_request]),
        decision(&approve(&resolved_request)),
        done.clone(),
    ]);
    assert!(left.contains(&done));
    assert_eq!(controls(left), [local_request, hosted_request]);
}

#[test]
fn test_filter_approval_controls_deduplicates_pending_request_replay() {
    let (call, request) = asked("call_1", "approval_1");
    let again: Content = serde_json::from_value(serde_json::to_value(&request).unwrap()).unwrap();
    let left = remove_finished_approvals(vec![answer(&[&call, &request]), answer(&[&again])]);
    assert_eq!(controls(left), [request]);
}

#[test]
fn test_filter_approval_controls_keeps_response_without_terminal_result() {
    let (call, request) = asked("call_pending", "approval_pending");
    let response = approve(&request);
    let messages = vec![answer(&[&call, &request]), decision(&response)];
    assert_eq!(
        contents(remove_finished_approvals(messages)),
        [call, response]
    );
}

#[test]
fn test_filter_approval_controls_consumes_terminal_result_regardless_of_text() {
    for text in RESULTS {
        let (call, request) = asked("call_pending", "approval_pending");
        let done = result("call_pending", text);
        let left = remove_finished_approvals(vec![
            answer(&[&call, &request]),
            decision(&approve(&request)),
            done.clone(),
        ]);
        assert!(left.contains(&done), "{text}");
        assert_eq!(controls(left), [], "{text}");
    }
}

#[test]
fn test_filter_approval_controls_discards_response_after_terminal_result() {
    for text in RESULTS {
        let (first_call, first_request) = asked("reused", "approval_1");
        let (second_call, second_request) = asked("reused", "approval_2");
        let left = remove_finished_approvals(vec![
            answer(&[&first_call, &first_request]),
            result("reused", text),
            decision(&approve(&first_request)),
            answer(&[&second_call, &second_request]),
        ]);
        assert_eq!(controls(left), [second_request], "{text}");
    }
}

#[test]
fn test_filter_approval_controls_correlates_replacement_by_occurrence() {
    let replacement = |id: &str, request_id: &str| {
        let mut call = FunctionCall::new("reused", "guarded", "{}");
        call.id = Some(id.to_owned());
        let call = Content::from(call);
        let request = Content::approval_request(request_id, call.clone())
            .with_property("_replacement_approval_request", true);
        (call, request)
    };
    let (first_call, first_request) = replacement("occurrence-1", "replacement-1");
    let (second_call, second_request) = replacement("occurrence-2", "replacement-2");
    let response = Content::approval_response("occurrence-2", true, Some(second_call.clone()));
    let left = remove_finished_approvals(vec![
        answer(&[&first_call, &first_request]),
        answer(&[&second_call, &second_request]),
        decision(&response),
        result("reused", "done"),
    ]);
    assert_eq!(controls(left), [first_request]);
}
