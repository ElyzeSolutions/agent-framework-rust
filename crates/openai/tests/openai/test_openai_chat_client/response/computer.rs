//! The model uses a computer.

use agent_framework_core::types::{Content, ContentKind, ErrorKind, FinishReason};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, contents, context, done, only, read, stream, to_json, types, whole,
};

fn call(number: u32) -> Value {
    json!({
        "type": "computer_call",
        "id": format!("cu_{number}"),
        "call_id": format!("call_{number}"),
        "actions": [{"type": "screenshot"}],
        "pending_safety_checks": [],
        "status": "completed",
    })
}

fn screenshot() -> Value {
    json!({
        "type": "computer_call_output",
        "id": "cco_1",
        "call_id": "call_1",
        "output": {"type": "computer_screenshot", "file_id": "file_1"},
        "status": "completed",
    })
}

#[test]
fn test_parse_computer_call_preserves_batched_actions_ids_and_safety_checks() {
    let actions = json!([
        {"type": "click", "button": "left", "x": 12, "y": 34},
        {"type": "keypress", "keys": ["CTRL", "A"]},
    ]);
    let checks = json!([
        {"id": "check_1", "code": "malicious_instructions", "message": "Review."},
    ]);
    let answer = whole(json!([{
        "type": "computer_call",
        "id": "cu_item_1",
        "call_id": "call_1",
        "actions": actions,
        "pending_safety_checks": checks,
        "status": "completed",
    }]));
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    assert_eq!(
        to_json(only(&answer.messages[0].contents)),
        json!({
            "type": "computer_tool_call",
            "id": "cu_item_1",
            "call_id": "call_1",
            "actions": actions,
            "pending_safety_checks": checks,
            "status": "completed",
            "user_input_request": true,
            "additional_properties": {},
        })
    );
}

#[test]
fn test_parse_completed_computer_pair_keeps_audit_items_without_requesting_input() {
    let contents = contents(json!([call(1), screenshot(), call(2)]));
    assert_eq!(
        types(&contents),
        [
            "computer_tool_call",
            "computer_tool_result",
            "computer_tool_call"
        ]
    );
    let restored = Content::from_json(contents[0].to_json()).unwrap();
    for completed in [&contents[0], &restored] {
        assert!(completed.as_computer_call().unwrap().informational_only);
        assert!(!completed.user_input_request);
    }
    assert_eq!(contents[1].as_computer_result().unwrap().call_id, "call_1");
    let open = contents.iter().filter(|it| it.user_input_request);
    let open: Vec<_> = open
        .map(|content| {
            let call = content.as_computer_call().unwrap();
            (&*call.id, &*call.call_id)
        })
        .collect();
    assert_eq!(open, [("cu_2", "call_2")]);
}

#[test]
fn test_parse_computer_output_rejects_missing_screenshot() {
    let no_screenshot = "must contain a computer screenshot";
    for (output, expected) in [
        (json!(null), no_screenshot),
        (json!({"type": "text"}), no_screenshot),
        (
            json!({"type": "computer_screenshot"}),
            "missing its image URL or file ID",
        ),
    ] {
        let item = json!({"type": "computer_call_output", "call_id": "call_1", "output": output});
        let whole = read(&answer(json!([item])), &context()).unwrap_err();
        let streamed = stream(&[done(&item)]).end.unwrap_err();
        for error in [whole, streamed] {
            assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
            assert!(error.to_string().contains(expected), "{error}");
        }
    }
}

/// The update was delivered before the screenshot came, so its call is still open there. The answer has the closed call.
#[test]
fn test_streamed_computer_call_and_screenshot_emit_only_once_on_done() {
    let mut started = call(1);
    started["actions"] = json!(null);
    let mut finished = call(1);
    finished["actions"] = json!([
        {"type": "move", "x": 1, "y": 2},
        {"type": "click", "x": 1, "y": 2},
    ]);
    let read = stream(&[
        added(&started),
        done(&finished),
        added(&screenshot()),
        done(&screenshot()),
    ]);
    let expected = ["computer_tool_call", "computer_tool_result"];
    let updates = read.updates.iter().flat_map(|update| &update.contents);
    let updates: Vec<_> = updates.cloned().collect();
    assert_eq!(types(&updates), expected);
    let call = read.updates[1].contents[0].as_computer_call().unwrap();
    assert_eq!(call.actions[1]["type"], "click");
    let result = read.updates[3].contents[0].as_computer_result().unwrap();
    let image = result.screenshot.as_deref().unwrap();
    let ContentKind::HostedFile(file) = &image.kind else {
        panic!("{image:?}")
    };
    assert_eq!(file.file_id, "file_1");

    let contents = read.contents();
    assert_eq!(types(&contents), expected);
    assert!(!contents.iter().any(|content| content.user_input_request));
    assert!(contents[0].as_computer_call().unwrap().informational_only);
}
