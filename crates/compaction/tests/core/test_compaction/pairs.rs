use agent_framework_compaction::{SlidingWindowStrategy, approval_pairs, extend};
use agent_framework_core::types::{Content, FunctionCall, Message, Role};

use crate::support::{
    annotated, assistant, call, call_with_result, compact, group, hidden, mark, model,
    reasoning_and_calls, result,
};

/// A call with an id of its own, a request for it and the answer of a person.
fn approval(id: &str) -> (Content, Content, Content) {
    let call = Content::from(FunctionCall {
        id: Some(id.to_owned()),
        ..FunctionCall::new(id, "f", "{}")
    });
    let request = Content::approval_request(id, call.clone());
    let response = Content::approval_response(id, true, Some(call.clone()));
    (call, request, response)
}

fn person(content: Content) -> Message {
    Message::new(Role::USER, vec![content])
}

#[test]
fn test_group_annotations_pair_nonadjacent_function_result_by_call_id() {
    let list = annotated(vec![
        reasoning_and_calls(&["c1"]),
        assistant("approval completed"),
        result("c1", "ok"),
    ]);
    assert_eq!(group(&list, 2), group(&list, 0));
    assert_eq!(mark(&list, 2).index, mark(&list, 0).index);
    assert!(mark(&list, 2).has_reasoning);
    assert_ne!(group(&list, 1), group(&list, 0));
}

#[test]
fn test_group_annotations_keep_approval_request_response_and_result_atomic() {
    let (call, request, response) = approval("c1");
    let list = annotated(vec![
        model(vec![call, request]),
        person(response),
        result("c1", "ok"),
        assistant("done"),
    ]);
    assert_eq!([group(&list, 1), group(&list, 2)], [group(&list, 0); 2]);
    assert_ne!(group(&list, 3), group(&list, 0));
}

#[test]
fn test_duplicate_approval_request_pairs_latest_occurrence_once() {
    let (first_call, first_request, first_response) = approval("c1");
    let (second_call, second_request, second_response) = approval("c2");
    let messages = [
        model(vec![
            first_call,
            second_call,
            first_request,
            second_request.clone(),
        ]),
        person(first_response),
        model(vec![second_request]),
        person(second_response),
    ];
    assert_eq!(approval_pairs(&messages), [(0, 1), (2, 3)]);
}

#[test]
fn test_group_annotations_link_separate_approval_request_to_original_call() {
    let (call, request, response) = approval("c1");
    let list = annotated(vec![
        model(vec![call]),
        model(vec![request]),
        person(response),
        result("c1", "ok"),
        assistant("done"),
    ]);
    assert_eq!(
        [1, 2, 3].map(|place| group(&list, place)),
        [group(&list, 0); 3]
    );
    assert_ne!(group(&list, 4), group(&list, 0));
}

#[test]
fn test_group_annotations_pair_multiple_nonadjacent_results_with_declaration() {
    let list = annotated(vec![
        reasoning_and_calls(&["c1", "c2"]),
        assistant("first approval"),
        result("c1", "ok1"),
        assistant("second approval"),
        result("c2", "ok2"),
    ]);
    for place in [2, 4] {
        assert_eq!(group(&list, place), group(&list, 0));
        assert_eq!(mark(&list, place).index, mark(&list, 0).index);
    }
}

#[test]
fn test_group_annotations_merge_declaration_groups_for_combined_result_message() {
    let both = vec![
        Content::function_result("c1", "ok1"),
        Content::function_result("c2", "ok2"),
    ];
    let list = annotated(vec![
        call("c1"),
        assistant("between calls"),
        call("c2"),
        assistant("approval completed"),
        Message::tool(both),
    ]);
    for place in [2, 4] {
        assert_eq!(group(&list, place), group(&list, 0));
        assert_eq!(mark(&list, place).index, mark(&list, 0).index);
    }
}

#[test]
fn test_group_annotations_leave_unmatched_result_separate_from_pending_call() {
    let list = annotated(vec![
        call("pending"),
        assistant("waiting"),
        result("unknown", "result"),
    ]);
    assert_ne!(group(&list, 0), group(&list, 2));
}

#[test]
fn test_group_annotations_do_not_pair_result_before_declaration() {
    let list = annotated(vec![
        result("late", "result"),
        assistant("between"),
        call("late"),
    ]);
    assert_ne!(group(&list, 0), group(&list, 2));
}

#[test]
fn test_group_annotations_do_not_pair_ambiguous_duplicate_call_ids() {
    let list = annotated(vec![
        call("duplicate"),
        assistant("between declarations"),
        call("duplicate"),
        assistant("before result"),
        result("duplicate", "result"),
    ]);
    assert_ne!(group(&list, 4), group(&list, 0));
    assert_ne!(group(&list, 4), group(&list, 2));
}

#[test]
fn test_group_annotations_pair_completed_reused_call_id_occurrences() {
    let list = annotated(vec![
        call("reused"),
        result("reused", "first"),
        call("reused"),
        assistant("approval completed"),
        result("reused", "second"),
    ]);
    assert_eq!(group(&list, 0), group(&list, 1));
    assert_eq!(group(&list, 2), group(&list, 4));
    assert_ne!(group(&list, 0), group(&list, 2));
    assert_ne!(group(&list, 3), group(&list, 2));
}

#[test]
fn test_group_annotations_close_assistant_embedded_result_before_reused_call_id() {
    let list = annotated(vec![
        call_with_result("reused", "first"),
        call("reused"),
        assistant("approval completed"),
        result("reused", "second"),
    ]);
    assert_eq!(group(&list, 3), group(&list, 1));
    assert_ne!(group(&list, 0), group(&list, 1));
    assert_ne!(group(&list, 2), group(&list, 1));
}

#[tokio::test]
async fn test_sliding_window_does_not_retain_orphan_result_after_assistant_embedded_result() {
    let mut list = annotated(vec![
        call_with_result("reused", "first"),
        call("reused"),
        assistant("approval completed"),
    ]);
    extend(&mut list, [result("reused", "second")], None);

    let strategy = SlidingWindowStrategy::new(2)
        .unwrap()
        .preserve_system(false);
    compact(&strategy, &mut list).await;

    assert_eq!(hidden(&list), [true, false, false, false]);
    assert_eq!(group(&list, 1), group(&list, 3));
}

#[tokio::test]
async fn test_sliding_window_keeps_reused_call_id_occurrences_atomic() {
    let mut list = annotated(vec![
        call("reused"),
        result("reused", "first"),
        call("reused"),
        assistant("approval completed"),
        result("reused", "second"),
    ]);

    let strategy = SlidingWindowStrategy::new(1)
        .unwrap()
        .preserve_system(false);
    compact(&strategy, &mut list).await;

    assert_eq!(hidden(&list), [true, true, true, false, true]);
    assert_eq!(group(&list, 2), group(&list, 4));
}
