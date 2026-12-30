//! Actions on a computer.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, ErrorKind, Message, SafetyCheck};
use serde_json::json;

use crate::requests::{assistant, continued, stateless, stored, types, write};

fn check() -> Vec<SafetyCheck> {
    vec![SafetyCheck {
        id: "check_1".into(),
        ..SafetyCheck::default()
    }]
}

#[test]
fn test_computer_stateless_replay_and_service_continuation() {
    let actions = vec![
        json!({"type": "move", "x": 2, "y": 3}),
        json!({"type": "click", "x": 2, "y": 3}),
    ];
    let mut call = Content::computer_call("cu_1", "call_1", actions.clone()).unwrap();
    call.as_computer_call_mut().unwrap().pending_safety_checks = Some(check());
    let screenshot = Content::data(b"screenshot", "image/png");
    let uri = screenshot.as_media().unwrap().uri.clone();
    let mut result = Content::computer_result("call_1", Some(screenshot)).unwrap();
    let body = result.as_computer_result_mut().unwrap();
    body.acknowledged_safety_checks = Some(check());
    let messages = [assistant(vec![call]), Message::tool(vec![result])];
    let whole = stateless(&messages);
    assert_eq!(types(&whole), ["computer_call", "computer_call_output"]);
    assert_eq!(whole[0]["id"], "cu_1");
    assert_eq!(whole[0]["call_id"], "call_1");
    assert_eq!(whole[0]["actions"], json!(actions));
    assert_eq!(
        whole[0]["pending_safety_checks"],
        json!([{"id": "check_1"}])
    );
    assert_eq!(whole[1]["call_id"], "call_1");
    assert_eq!(whole[1]["output"]["image_url"], uri);
    assert_eq!(
        whole[1]["acknowledged_safety_checks"],
        json!([{"id": "check_1"}])
    );
    assert_eq!(continued(&messages), whole[1..]);
}

#[test]
fn test_computer_result_without_screenshot_is_rejected_by_openai() {
    let actions = vec![json!({"type": "screenshot"})];
    let messages = [
        assistant(vec![
            Content::computer_call("cu_1", "call_1", actions).unwrap(),
        ]),
        Message::tool(vec![Content::computer_result("call_1", None).unwrap()]),
    ];
    for options in [ChatOptions::default(), stored()] {
        let error = write(&messages, options).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        let reason = "Computer results require a call_id and screenshot";
        assert!(error.message().contains(reason), "{error}");
    }
}
