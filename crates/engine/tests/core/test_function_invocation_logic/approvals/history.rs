//! A history can have old answers and old results. They are never an answer for the batch that waits.

use agent_framework_core::types::{Content, Message};

use super::stateful::{APPROVED, Batch};
use super::stateless::host;
use super::{assistant, from_tool, host_result, user};

/// The one call of the host in most of these tests.
const HOST: (&str, &str) = ("host-occurrence", "host");

fn result(text: &str) -> Content {
    host_result(None, "host", text)
}

/// An older call of the host. Python tests the old results without their calls, but no model gets a result without a call.
fn old_call(call_id: &str) -> Message {
    assistant(vec![host("old-occurrence", call_id)])
}

/// Two calls of the host with one `call_id`.
const TWO: [(&str, &str); 2] = [
    ("host-occurrence-1", "shared-host"),
    ("host-occurrence-2", "shared-host"),
];

fn first() -> Content {
    host_result(Some("host-occurrence-1"), "shared-host", "first")
}

/// A result for [`TWO`] that does not say which call it is for.
fn shared(text: &str) -> Content {
    host_result(None, "shared-host", text)
}

#[tokio::test]
async fn test_active_mixed_pause_ignores_historical_idless_result_with_reused_call_id() {
    let batch = Batch::new(&[("current-host-occurrence", "current-host")]);
    let history = vec![
        assistant(vec![
            host("old-completed-occurrence", "current-host"),
            host("old-abandoned-occurrence", "old-abandoned"),
        ]),
        from_tool(vec![host_result(None, "current-host", "old result")]),
    ];
    let id = Some("current-host-occurrence");
    let answers = vec![
        batch.yes(),
        host_result(id, "current-host", "current result"),
    ];
    let end = batch.run(history, vec![user(answers)]).await;
    assert_eq!(end.results(), ["old result", APPROVED, "current result"]);
}

#[tokio::test]
async fn test_active_mixed_pause_accepts_idless_host_result_before_approval_in_same_message() {
    let batch = Batch::new(&[HOST]);
    let history = vec![
        old_call("host"),
        from_tool(vec![result("historical result")]),
    ];
    let answers = vec![result("current result"), batch.yes()];
    let end = batch.run(history, vec![user(answers)]).await;
    let expected = ["historical result", APPROVED, "current result"];
    assert_eq!(end.results(), expected);
}

/// The same without the old call. A service refuses the old result then, so the model does not get it. The one of the caller stays.
#[tokio::test]
async fn an_old_result_without_its_call_is_in_no_request() {
    let batch = Batch::new(&[HOST]);
    let history = vec![from_tool(vec![result("historical result")])];
    let answers = vec![result("current result"), batch.yes()];
    let end = batch.run(history, vec![user(answers)]).await;
    assert_eq!(end.results(), [APPROVED, "current result"]);
}

/// A program without a history sends the whole conversation. Then an equal result can be the old one again, and the batch waits.
#[tokio::test]
async fn an_old_result_that_comes_again_with_its_call_is_no_answer() {
    let batch = Batch::new(&[HOST]);
    let old = || from_tool(vec![result("same")]);
    let input = vec![old_call("host"), old(), old(), user(vec![batch.yes()])];
    batch.run(Vec::new(), input).await.assert_waits();
    let end = batch.run(vec![old_call("host"), old()], vec![old()]).await;
    assert_eq!(end.results(), ["same", APPROVED, "same"]);
}

#[tokio::test]
async fn test_active_mixed_pause_rejects_conflicting_host_first_idless_results() {
    for is_approval_staged in [false, true] {
        let batch = Batch::new(&[HOST]);
        let mut answers = vec![result("first"), result("second")];
        if is_approval_staged {
            batch.answer(vec![batch.yes()]).await.assert_waits();
        } else {
            answers.push(batch.yes());
        }
        let end = batch.answer(answers).await;
        end.assert_refused("Conflicting id-less Host responses");
    }
}

#[tokio::test]
async fn test_active_mixed_pause_exact_host_result_precedes_weak_idless_candidate() {
    let batch = Batch::new(&[HOST]);
    let exact = host_result(Some("host-occurrence"), "host", "exact");
    let end = batch.answer(vec![result("weak"), exact, batch.yes()]).await;
    // Python keeps the weak result in the conversation. It has no call, so the model does not get it here.
    assert_eq!(end.results(), [APPROVED, "exact"]);
}

#[tokio::test]
async fn test_active_mixed_pause_staged_approval_replay_does_not_anchor_full_history() {
    let batch = Batch::new(&[HOST]);
    batch.answer(vec![batch.yes()]).await.assert_waits();
    let history = vec![
        old_call("host"),
        user(vec![batch.yes()]),
        from_tool(vec![result("stale")]),
    ];
    let end = batch
        .run(history, vec![user(vec![result("current")])])
        .await;
    assert_eq!(end.results(), ["stale", APPROVED, "current"]);
}

#[tokio::test]
async fn test_active_mixed_pause_staged_exact_host_replay_does_not_anchor_full_history() {
    let batch = Batch::new(&TWO);
    batch
        .answer(vec![batch.yes(), first()])
        .await
        .assert_waits();
    let history = vec![
        old_call("shared-host"),
        from_tool(vec![first()]),
        from_tool(vec![shared("stale")]),
    ];
    let input = vec![user(vec![shared("current")])];
    let end = batch.run(history, input).await;
    assert_eq!(end.results(), ["stale", APPROVED, "first", "current"]);
}

#[tokio::test]
async fn test_active_mixed_pause_removes_at_most_one_attributed_replay_per_staged_item() {
    // Python also tests that one object stands in two places. In Rust each part has one place.
    for has_copy_in_input in [false, true] {
        let batch = Batch::new(&TWO);
        batch
            .answer(vec![batch.yes(), first()])
            .await
            .assert_waits();
        let history = vec![
            old_call("shared-host"),
            from_tool(vec![shared("first")]),
            from_tool(vec![shared("first")]),
        ];
        let second = host_result(Some("host-occurrence-2"), "shared-host", "second");
        let mut answers = vec![second];
        if has_copy_in_input {
            answers.insert(0, shared("first"));
        }
        let end = batch.run(history, vec![user(answers)]).await;
        assert_eq!(end.results(), ["first", APPROVED, "first", "second"]);
    }
}

#[tokio::test]
async fn test_active_mixed_pause_stages_idless_host_before_approval_across_resumes() {
    for has_empty_message in [false, true] {
        let batch = Batch::new(&[HOST]);
        let mut input = vec![user(vec![result("host result")])];
        if has_empty_message {
            input.push(user(Vec::new()));
        }
        batch.run(Vec::new(), input).await.assert_waits();
        let end = batch.answer(vec![batch.yes()]).await;
        assert_eq!(end.results(), [APPROVED, "host result"]);
    }
}

#[tokio::test]
async fn test_active_mixed_pause_accepts_host_before_approval_across_current_messages() {
    let batch = Batch::new(&[HOST]);
    let input = vec![
        from_tool(vec![result("host result")]),
        user(vec![batch.yes()]),
    ];
    let end = batch.run(Vec::new(), input).await;
    assert_eq!(end.results(), [APPROVED, "host result"]);
}

#[tokio::test]
async fn test_active_mixed_pause_does_not_stage_attributed_history_without_current_anchor() {
    let batch = Batch::new(&[HOST]);
    let history = vec![from_tool(vec![result("stale")])];
    batch.run(history, Vec::new()).await.assert_waits();
    batch.answer(vec![batch.yes()]).await.assert_waits();
}

#[tokio::test]
async fn test_active_mixed_pause_does_not_anchor_or_collect_attributed_history() {
    let batch = Batch::new(&[HOST]);
    let history: Vec<Message> = vec![
        user(vec![batch.yes()]),
        from_tool(vec![result("historical")]),
    ];
    batch.run(history.clone(), Vec::new()).await.assert_waits();
    let input = vec![user(vec![batch.yes()])];
    batch.run(history, input).await.assert_waits();
}
