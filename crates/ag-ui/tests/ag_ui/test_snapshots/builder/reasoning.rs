//! Reasoning in the conversation of a workflow.

use super::*;

#[test]
fn test_workflow_snapshot_builder_folds_reasoning_into_snapshot() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "step one "),
        thought("reason-1", "step two"),
        thought_end("reason-1"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "step one step two"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_keeps_reasoning_in_emission_order() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "planning"),
        thought_end("reason-1"),
        call("call-a", "toolA"),
        result("result-a", "call-a", "resA"),
        text_start("text-1"),
        text("text-1", "done"),
        text_end("text-1"),
    ]);
    assert_eq!(
        shapes(&messages),
        json!([
            ["reasoning", "planning"],
            ["assistant", ["call-a"]],
            ["tool", "call-a"],
            ["assistant", "done"],
        ])
    );
}

#[test]
fn test_workflow_snapshot_builder_captures_reasoning_encrypted_value() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "hidden"),
        protected("reason-1", "cipher"),
        thought_end("reason-1"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "hidden", "encryptedValue": "cipher"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_flushes_reasoning_left_open_at_build() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "unterminated"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "unterminated"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_separates_consecutive_reasoning_blocks() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "first"),
        thought_start("reason-2"),
        thought("reason-2", "second"),
    ]);
    assert_eq!(
        messages,
        json!([
            {"id": "reason-1", "role": "reasoning", "content": "first"},
            {"id": "reason-2", "role": "reasoning", "content": "second"},
        ])
    );
}

#[test]
fn test_workflow_snapshot_builder_folds_reasoning_content_without_a_start_event() {
    assert_eq!(
        seen(&[thought("reason-1", "orphaned")]),
        json!([{"id": "reason-1", "role": "reasoning", "content": "orphaned"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_keeps_encrypted_only_reasoning_ended_before_its_value() {
    let messages = seen(&[
        block("reason-1"),
        thought_start("reason-1"),
        thought_end("reason-1"),
        protected("reason-1", "cipher"),
        block_end("reason-1"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "", "encryptedValue": "cipher"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_drops_reasoning_with_neither_text_nor_encrypted_value() {
    let messages = seen(&[
        block("reason-1"),
        thought_start("reason-1"),
        thought_end("reason-1"),
        block_end("reason-1"),
    ]);
    assert_eq!(messages, json!([]));
}

#[test]
fn test_workflow_snapshot_builder_closes_previous_block_on_new_reasoning_start() {
    let messages = seen(&[
        block("reason-1"),
        thought_start("reason-1"),
        thought("reason-1", "first"),
        block("reason-2"),
        thought_start("reason-2"),
        thought("reason-2", "second"),
        thought_end("reason-2"),
    ]);
    assert_eq!(
        messages,
        json!([
            {"id": "reason-1", "role": "reasoning", "content": "first"},
            {"id": "reason-2", "role": "reasoning", "content": "second"},
        ])
    );
}

#[test]
fn test_workflow_snapshot_builder_ignores_reasoning_end_for_unopened_message() {
    let messages = seen(&[
        block_end("never-opened"),
        thought_start("reason-1"),
        thought("reason-1", "kept"),
        block_end("other"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "kept"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_keeps_output_before_later_reasoning() {
    let messages = seen(&[
        text_start("text-1"),
        text("text-1", "visible output"),
        block("reason-1"),
        thought_start("reason-1"),
        thought("reason-1", "later thought"),
    ]);
    assert_eq!(
        shapes(&messages),
        json!([
            ["assistant", "visible output"],
            ["reasoning", "later thought"]
        ])
    );
}

#[test]
fn test_workflow_snapshot_builder_keeps_encrypted_only_reasoning_addressable_across_text() {
    let messages = seen(&[
        block("reason-1"),
        thought_start("reason-1"),
        thought_end("reason-1"),
        text_start("text-1"),
        text("text-1", "visible"),
        text_end("text-1"),
        protected("reason-1", "enc-1"),
    ]);
    assert_eq!(each(&messages, "role"), json!(["reasoning", "assistant"]));
    assert_eq!(
        messages[0],
        json!({"id": "reason-1", "role": "reasoning", "content": "", "encryptedValue": "enc-1"})
    );
}

#[test]
fn test_workflow_snapshot_builder_splits_text_resumed_after_reasoning() {
    let messages = seen(&[
        text_start("text-1"),
        text("text-1", "part one "),
        block("reason-1"),
        thought_start("reason-1"),
        thought("reason-1", "thought"),
        // The provider uses the id of the text again when the text goes on.
        text("text-1", "part two"),
        text_end("text-1"),
    ]);
    assert_eq!(
        shapes(&messages),
        json!([
            ["assistant", "part one "],
            ["reasoning", "thought"],
            ["assistant", "part two"]
        ])
    );
    assert_eq!(set(&each(&messages, "id")).len(), 3);
    assert_eq!(messages[0]["id"], "text-1");
}

#[test]
fn test_workflow_snapshot_builder_keeps_reasoning_before_a_tool_result() {
    let messages = seen(&[
        call_in("msg-1", "call-1", "toolA"),
        block("reason-1"),
        thought_start("reason-1"),
        thought("reason-1", "deciding"),
        result("result-1", "call-1", "done"),
    ]);
    assert_eq!(
        each(&messages, "role"),
        json!(["assistant", "reasoning", "tool"])
    );
}

#[test]
fn test_workflow_snapshot_builder_ignores_repeated_reasoning_start_for_open_block() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "first "),
        thought_start("reason-1"),
        thought("reason-1", "second"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "first second"}])
    );
}

#[test]
fn test_workflow_snapshot_reasoning_between_tool_call_and_result_stays_convertible() {
    let snapshot = seen(&[
        call_in("msg-1", "call-1", "toolA"),
        arguments("call-1", r#"{"a": 1}"#),
        block("reason-1"),
        thought_start("reason-1"),
        thought("reason-1", "deciding"),
        result("result-1", "call-1", "ok"),
    ]);
    assert_eq!(
        each(&snapshot, "role"),
        json!(["assistant", "reasoning", "tool"])
    );
    let read = messages_from_json(objects(&snapshot)).expect("the messages");
    let has_call = |it: &Message| {
        it.contents
            .iter()
            .any(|one| one.as_function_call().is_some())
    };
    let has_result = |it: &Message| {
        it.contents
            .iter()
            .any(|one| one.as_function_result().is_some())
    };
    let call = read.iter().position(has_call).expect("the call");
    let result = read.iter().position(has_result).expect("the result");
    assert_eq!(result, call + 1);
}

#[test]
fn test_workflow_snapshot_builder_keeps_reasoning_shell_addressable_after_a_build() {
    let mut builder = SnapshotBuilder::default();
    let shell = [
        block("reason-1"),
        thought_start("reason-1"),
        thought_end("reason-1"),
    ];
    assert_eq!(see(&mut builder, &shell), json!([]));
    assert_eq!(
        see(&mut builder, &[protected("reason-1", "enc-late")]),
        json!([{"id": "reason-1", "role": "reasoning", "content": "", "encryptedValue": "enc-late"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_keeps_encrypted_reasoning_across_concurrent_text() {
    let id = "rs_0773abc2200cb36b006aa02287c0d0819";
    let messages = seen(&[
        block(id),
        thought_start(id),
        text_start("concurrent-1"),
        text("concurrent-1", "from the other branch"),
        text_end("concurrent-1"),
        // The provider sends the value two times.
        protected(id, "enc"),
        protected(id, "enc"),
        thought_end(id),
        block_end(id),
    ]);
    assert_eq!(each(&messages, "role"), json!(["reasoning", "assistant"]));
    assert_eq!(
        messages[0],
        json!({"id": id, "role": "reasoning", "content": "", "encryptedValue": "enc"})
    );
}
