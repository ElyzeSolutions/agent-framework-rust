//! Calls of a computer and the pictures of its screen.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_foundry_hosting_responses::testkit::{
    is_valid_id, messages_of_history, new_id,
};
use agent_framework_testkit::Act;
use serde_json::{Value, json};

use crate::support::cites::assistant;
use crate::support::{Caller, agent, content, host, map, messages, parse, types};

fn computer_call(id: &str, call_id: &str, actions: &Value) -> Content {
    content(json!({
        "type": "computer_tool_call", "id": id, "call_id": call_id, "actions": actions,
        "pending_safety_checks": [{"id": "check-1", "code": "untrusted", "message": "Review this page."}],
    }))
}

fn computer_result(call_id: &str, screenshot: &Value) -> Content {
    content(json!({
        "type": "computer_tool_result", "call_id": call_id, "screenshot": screenshot,
        "acknowledged_safety_checks": [{"id": "check-1"}],
    }))
}

fn png() -> Value {
    json!({"type": "data", "uri": "data:image/png;base64,cG5nLWRhdGE=", "media_type": "image/png"})
}

fn turn(call: Content, result: Content) -> Act {
    messages(vec![assistant(vec![call]), Message::tool(vec![result])])
}

fn contents(messages: &[Message]) -> Vec<Value> {
    let contents = messages.iter().flat_map(|message| &message.contents);
    contents
        .map(|content| serde_json::to_value(content).unwrap())
        .collect()
}

fn of_kind(messages: &[Message], kind: &str) -> Value {
    let found = contents(messages).into_iter();
    let mut found = found.filter(|content| content["type"] == kind);
    let first = found.next().unwrap();
    assert_eq!(found.next(), None);
    first
}

#[tokio::test]
async fn test_native_computer_call_and_result() {
    let id = new_id("cu", "");
    let actions = json!([
        {"type": "click", "x": 100, "y": 200}, {"type": "keypress", "keys": ["ENTER"]},
    ]);
    let call = computer_call(&id, "call-computer-1", &actions);
    let act = turn(call, computer_result("call-computer-1", &png()));
    let reply = Caller::local(host(&agent(act))).say("Hello", false).await;
    let output = reply.output();
    assert_eq!(types(&output), ["computer_call", "computer_call_output"]);
    let (call, result) = (&output[0], &output[1]);
    assert_eq!(call["id"], id);
    assert_eq!(call["call_id"], "call-computer-1");
    assert_eq!(call["actions"], actions);
    assert_eq!(call.get("action"), None);
    let checks = json!([{"id": "check-1", "code": "untrusted", "message": "Review this page."}]);
    assert_eq!(call["pending_safety_checks"], checks);
    assert_eq!(result["call_id"], "call-computer-1");
    let picture = json!({
        "type": "computer_screenshot", "image_url": "data:image/png;base64,cG5nLWRhdGE=",
    });
    assert_eq!(result["output"], picture);
    assert_eq!(
        result["acknowledged_safety_checks"],
        json!([{"id": "check-1"}])
    );
}

#[tokio::test]
async fn test_computer_result_without_screenshot_fails_response() {
    for is_stream in [false, true] {
        let call = computer_call(
            &new_id("cu", ""),
            "call-1",
            &json!([{"type": "screenshot"}]),
        );
        let act = turn(call, computer_result("call-1", &Value::Null));
        let caller = Caller::local(host(&agent(act)));
        let reply = caller.say("Hello", is_stream).await;
        reply.assert_failure(
            "server_error",
            "A computer result requires a call_id and screenshot.",
        );
    }
}

#[tokio::test]
async fn test_computer_items_with_provider_ids_use_valid_host_ids() {
    let actions = json!([{"type": "screenshot"}]);
    let call = computer_call(&format!("cu_{}", "a".repeat(32)), "call-1", &actions);
    let mut result = serde_json::to_value(computer_result("call-1", &png())).unwrap();
    result["id"] = json!(format!("cco_{}", "b".repeat(32)));
    let act = turn(call, content(result));
    let reply = Caller::local(host(&agent(act))).say("Hello", false).await;
    let output = reply.output();
    assert_eq!(types(&output), ["computer_call", "computer_call_output"]);
    for item in &output {
        assert!(is_valid_id(item["id"].as_str().unwrap()), "{item}");
        assert_eq!(item["call_id"], "call-1");
    }
    assert_eq!(output[0]["actions"], actions);
    assert_eq!(output[1]["output"]["image_url"], png()["uri"]);
    // The next turn gives the model the same call with the new id.
    let items: Vec<_> = output.into_iter().map(map).collect();
    let history = messages_of_history(&items).unwrap();
    let call = of_kind(&history, "computer_tool_call");
    assert_eq!(json!(items[0]["id"]), call["id"]);
    assert_eq!(call["actions"], actions);
    let result = of_kind(&history, "computer_tool_result");
    assert_eq!(result["call_id"], "call-1");
    assert_eq!(result["screenshot"]["uri"], png()["uri"]);
}

#[tokio::test]
async fn test_computer_items_survive_previous_response_history() {
    let id = new_id("cu", "");
    let actions = json!([
        {"type": "move", "x": 10, "y": 20}, {"type": "click", "x": 10, "y": 20},
    ]);
    let call = computer_call(&id, "call-history", &actions);
    let screen = json!({"type": "hosted_file", "file_id": "file-screenshot"});
    let agent = agent(turn(call, computer_result("call-history", &screen)));
    let caller = Caller::local(host(&agent));
    let first = caller.say("first", false).await;
    caller.follow("next", false, &first).await.complete();
    let input = &agent.requests()[1].input;
    let call = of_kind(input, "computer_tool_call");
    assert_eq!(call["id"], id);
    assert_eq!(call["call_id"], "call-history");
    assert_eq!(call["actions"], actions);
    let result = of_kind(input, "computer_tool_result");
    assert_eq!(result["call_id"], "call-history");
    assert_eq!(result["screenshot"]["file_id"], "file-screenshot");
}

#[tokio::test]
async fn test_computer_result_input_resumes_native_call_with_history() {
    let id = new_id("cu", "");
    let actions = json!([{"type": "click", "x": 10, "y": 20}]);
    let asks = messages(vec![assistant(vec![computer_call(
        &id,
        "call-wait",
        &actions,
    )])]);
    let agent = agent(asks).then(Act::say("done"));
    let caller = Caller::local(parse(host(&agent)));
    let first = caller.say("Use the computer", false).await;
    let picture = "data:image/png;base64,cG5n";
    let reply = caller
        .send(json!({
            "model": "test-model", "previous_response_id": first.id(), "stream": false,
            "input": [{
                "type": "computer_call_output", "call_id": "call-wait",
                "output": {"type": "computer_screenshot", "image_url": picture},
                "acknowledged_safety_checks": [{"id": "check-1"}],
            }],
        }))
        .await;
    reply.complete();
    let input = &agent.requests()[1].input;
    let call = of_kind(input, "computer_tool_call");
    assert_eq!(call["id"], id);
    assert_eq!(call["actions"], actions);
    let result = of_kind(input, "computer_tool_result");
    assert_eq!(result["call_id"], "call-wait");
    assert_eq!(result["screenshot"]["type"], "data");
    assert_eq!(result["screenshot"]["uri"], picture);
    assert_eq!(
        result["acknowledged_safety_checks"],
        json!([{"id": "check-1"}])
    );
    let of_tool = input.iter().filter(|it| it.role == Role::TOOL);
    assert_eq!(of_tool.count(), 1);
}
