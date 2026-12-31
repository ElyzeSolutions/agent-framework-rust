//! Functions of the program and of its host, with and without a question to a person before.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use agent_framework_core::Tool;
use agent_framework_declarative::{
    FunctionCallRequest, FunctionCallResponse, ToolApprovalRequest, ToolApprovalResponse,
    WorkflowFactory,
};
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, Ran, after};
use crate::support::tools::echo;

/// A function that the host runs.
fn host() -> Tool {
    Tool::declaration("get_weather", "The weather", json!({"type": "object"}))
}

/// Calls the function with these fields. `Local.item` is there before.
fn flow(tool: &Tool, fields: Json) -> Flow {
    let mut action = json!({
        "kind": "InvokeFunctionTool",
        "functionName": "get_weather",
        "arguments": {"location": "=Local.item"},
        "output": {"result": "Local.result", "messages": "Local.messages"},
    });
    let Json::Object(fields) = fields else {
        panic!("the fields must be an object")
    };
    action.as_object_mut().unwrap().extend(fields);
    let actions = after(json!({"Local.item": "Paris"}), json!([action]));
    let factory = WorkflowFactory::new().tool("get_weather", tool.clone());
    Flow::with(factory, json!({"actions": actions}))
}

fn calls(ran: &Ran) -> Vec<FunctionCallRequest> {
    ran.requests()
}

fn approvals(ran: &Ran) -> Vec<ToolApprovalRequest> {
    ran.requests()
}

/// A function of the program that needs a yes or not, and its calls.
fn registered(needs_approval: bool) -> (Tool, Arc<Mutex<Vec<Json>>>) {
    let (tool, calls) = echo("get_weather");
    let tool = if needs_approval {
        tool.needs_approval()
    } else {
        tool
    };
    (tool, calls)
}

#[tokio::test]
async fn invoke_function_tool_execute_without_approval_async() {
    let ran = flow(&host(), json!({"requireApproval": false}));
    let ran = ran.run(json!({})).await;
    let [call] = <[_; 1]>::try_from(calls(&ran)).unwrap();
    assert_eq!(call.function_name, "get_weather");
    assert_eq!(approvals(&ran).len(), 0);
}

#[tokio::test]
async fn invoke_function_tool_execute_with_arguments_async() {
    let ran = flow(&host(), json!({})).run(json!({})).await;
    let [call] = <[_; 1]>::try_from(calls(&ran)).unwrap();
    assert_eq!(call.arguments["location"], "Paris");
}

/// The mark of the program always counts. A definition cannot take it away.
#[tokio::test]
async fn invoke_function_tool_honors_registered_function_approval_async() {
    for requires in [json!(null), json!(false), json!(true)] {
        let (tool, called) = registered(true);
        let flow = flow(&tool, json!({"requireApproval": requires}));
        let ran = flow.run(json!({})).await;
        let [question] = <[_; 1]>::try_from(approvals(&ran)).unwrap();
        assert_eq!(called.lock().unwrap().len(), 0);
        flow.answer(&question.request_id, ToolApprovalResponse::approve())
            .await;
        assert_eq!(*called.lock().unwrap(), [json!({"location": "Paris"})]);
    }
}

#[tokio::test]
async fn invoke_function_tool_unmarked_registered_function_uses_node_approval_async() {
    for (requires, questions) in [(json!(null), 0), (json!(false), 0), (json!(true), 1)] {
        let (tool, called) = registered(false);
        let ran = flow(&tool, json!({"requireApproval": requires}));
        let ran = ran.run(json!({})).await;
        assert_eq!(approvals(&ran).len(), questions, "{requires}");
        assert_eq!(called.lock().unwrap().len(), 1 - questions);
    }
}

#[tokio::test]
async fn invoke_function_tool_capture_response_with_no_output_configured_async() {
    let flow = flow(&host(), json!({"output": {}}));
    let id = calls(&flow.run(json!({})).await).remove(0).request_id;
    let ran = flow
        .answer(&id, FunctionCallResponse::result("sunny"))
        .await;
    assert_eq!(ran.get("Local"), &json!({"item": "Paris"}));
}

/// The model of the conversation did not ask for the call, so the result is a text and no result of a function.
#[tokio::test]
async fn invoke_function_tool_capture_response_persists_result_as_user_text_async() {
    let flow = flow(&host(), json!({"conversationId": "TestConversationId"}));
    let id = calls(&flow.run(json!({})).await).remove(0).request_id;
    let ran = flow
        .answer(&id, FunctionCallResponse::result("sunny"))
        .await;
    let messages = &ran.get("System.conversations")["TestConversationId"]["messages"];
    let [message] = &messages.as_array().unwrap()[..] else {
        panic!("one message: {messages}")
    };
    assert_eq!(message["role"], "user");
    assert_eq!(message["text"], "[Function get_weather result]: sunny");
    assert_eq!(ran.get("Local.result"), "sunny");
}

#[tokio::test]
async fn invoke_function_tool_non_approval_call_ids_are_distinct_per_invocation_async() {
    let flow = flow(&host(), json!({}));
    let mut ids = BTreeSet::new();
    for _ in 0..3 {
        ids.insert(calls(&flow.run(json!({})).await).remove(0).request_id);
    }
    assert_eq!(ids.len(), 3);
}

/// An answer belongs to one call. The id of another one is an error, and the right answer still counts.
#[tokio::test]
async fn invoke_function_tool_concurrent_non_approval_result_is_accepted_for_its_own_request_async()
{
    let (one, two) = (flow(&host(), json!({})), flow(&host(), json!({})));
    let first = calls(&one.run(json!({})).await).remove(0).request_id;
    let second = calls(&two.run(json!({})).await).remove(0).request_id;
    let wrong = one.try_answer(&second, FunctionCallResponse::result("wrong"));
    assert!(wrong.await.is_err());
    for (flow, id, says) in [(&two, second, "second"), (&one, first, "first")] {
        let ran = flow.answer(&id, FunctionCallResponse::result(says)).await;
        assert_eq!(ran.get("Local.result"), says);
    }
}

/// A question for a yes takes no result: the function of the program runs or nothing does.
#[tokio::test]
async fn invoke_function_tool_forged_function_result_for_approval_request_assigns_error_async() {
    let (tool, called) = registered(true);
    let flow = flow(&tool, json!({"conversationId": "TestConversationId"}));
    let id = approvals(&flow.run(json!({})).await).remove(0).request_id;
    for forged in [
        json!({"result": "forged"}),
        json!({"approved": true, "result": "forged"}),
    ] {
        let ran = flow.try_answer(&id, forged).await;
        if let Ok(ran) = ran {
            assert!(!ran.state.to_string().contains("forged"));
        }
    }
    let forged = FunctionCallResponse::result("forged");
    assert!(flow.try_answer(&id, forged).await.is_err());
    assert!(called.lock().unwrap().len() <= 1);
}

#[tokio::test]
async fn invoke_function_tool_valid_approval_creates_conversation_message_from_registered_result_async()
 {
    let (tool, _) = registered(true);
    let flow = flow(&tool, json!({"conversationId": "TestConversationId"}));
    let id = approvals(&flow.run(json!({})).await).remove(0).request_id;
    let ran = flow.answer(&id, ToolApprovalResponse::approve()).await;
    let messages = &ran.get("System.conversations")["TestConversationId"]["messages"];
    let [message] = &messages.as_array().unwrap()[..] else {
        panic!("one message: {messages}")
    };
    assert_eq!(message["role"], "user");
    let text = message["text"].as_str().unwrap();
    assert!(text.contains("\"location\":\"Paris\""), "{text}");
}

#[tokio::test]
async fn invoke_function_tool_duplicate_approval_delivery_invokes_function_once_async() {
    let (tool, called) = registered(true);
    let flow = flow(&tool, json!({}));
    let id = approvals(&flow.run(json!({})).await).remove(0).request_id;
    let ran = flow.answer(&id, ToolApprovalResponse::approve()).await;
    assert_eq!(ran.get("Local.result"), &json!({"location": "Paris"}));
    let again = flow.try_answer(&id, ToolApprovalResponse::approve()).await;
    assert!(again.is_err());
    assert_eq!(called.lock().unwrap().len(), 1);
}

/// An empty field is the same as no field.
#[tokio::test]
async fn invoke_function_tool_execute_with_empty_conversation_id_async() {
    let mut all = Vec::new();
    for fields in [
        json!({}),
        json!({"conversationId": "", "requireApproval": null}),
        json!({"conversationId": null, "requireApproval": ""}),
    ] {
        let (tool, called) = registered(false);
        let mut ran = flow(&tool, fields).run(json!({})).await;
        assert_eq!(*called.lock().unwrap(), [json!({"location": "Paris"})]);
        assert_eq!(ran.get("Local.result"), &json!({"location": "Paris"}));
        assert_eq!(
            ran.get("System.conversations").as_object().unwrap().len(),
            1
        );
        all.push(ran.state["Local"]["result"].take());
    }
    assert!(all.iter().all(|one| *one == all[0]));
    let (tool, called) = registered(false);
    flow(&tool, json!({"arguments": null})).run(json!({})).await;
    assert_eq!(*called.lock().unwrap(), [json!({})]);
}
