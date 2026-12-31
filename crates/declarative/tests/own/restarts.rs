//! What a workflow keeps when it stops, and what a tool can do to it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, SET_BY_THE_PROGRAM};
use agent_framework_core::{Tool, ToolError};
use agent_framework_declarative::{
    FunctionCallRequest, FunctionCallResponse, ToolApprovalRequest, ToolApprovalResponse,
    WorkflowFactory,
};
use serde_json::{Value, json};

use crate::support::flow::{Flow, say};
use crate::support::tools::echo;

/// Asks something, goes on in another process, and gives the state.
async fn survives(before: Value, after: Value) -> Value {
    let mut actions = before.as_array().unwrap().clone();
    actions.push(json!({"kind": "Question", "prompt": "?", "variable": "Local.answer"}));
    actions.extend(after.as_array().unwrap().iter().cloned());
    let definition = json!({"actions": actions});
    let flow = Flow::with(WorkflowFactory::new(), definition.clone());
    let asked = flow.run(json!({})).await;
    let next = WorkflowFactory::new().workflow_from_value(&definition.into());
    let id = &asked.questions()[0].request_id;
    let (_, ran) = flow.restored(next.unwrap(), |_| {}, id, say("on")).await;
    ran.get("Local").clone()
}

#[tokio::test]
async fn a_large_number_is_exact_after_a_restart() {
    let set = |name: &str, value: &str| json!({"kind": "SetVariable", "variable": format!("Local.{name}"), "value": value});
    let local = survives(
        json!([
            set("large", "=1234567890123456789012345678"),
            set("small", "=0.1234567890123456789012345678"),
        ]),
        json!([
            set("one_more", "=Text(Local.large + 1)"),
            set("same", "=Text(Local.small)"),
        ]),
    )
    .await;
    assert_eq!(local["one_more"], "1234567890123456789012345679");
    assert_eq!(local["same"], "0.1234567890123456789012345678");
}

/// The mark of an exact number in a checkpoint is no name that an author has to avoid.
#[tokio::test]
async fn a_record_that_looks_like_a_saved_number_stays_a_record() {
    let record = json!({"$number": "5", "$$number": "6", "number": "7"});
    let local = survives(
        json!([{"kind": "SetVariable", "variable": "Local.record", "value": record}]),
        json!([{"kind": "SetVariable", "variable": "Local.copy", "value": "=Local.record.number"}]),
    )
    .await;
    assert_eq!(local["copy"], "7");
}

#[tokio::test]
async fn an_approved_function_of_the_host_waits_for_both_answers() {
    let tool = Tool::declaration("click", "", json!({"type": "object"})).needs_approval();
    let factory = WorkflowFactory::new().tool("click", tool);
    let definition = json!({"actions": [
        {"kind": "InvokeFunctionTool", "functionName": "click", "arguments": {"button": "send"},
         "output": {"result": "Local.result", "autoSend": false}},
        {"kind": "SendActivity", "activity": "{Local.result}"},
    ]});
    let flow = Flow::with(factory.clone(), definition.clone());
    let ran = flow.run(json!({})).await;
    assert_eq!(ran.requests::<FunctionCallRequest>().len(), 0);
    let [question] = <[ToolApprovalRequest; 1]>::try_from(ran.requests()).unwrap();

    let next = factory.workflow_from_value(&definition.into()).unwrap();
    let yes = ToolApprovalResponse::approve();
    let (flow, ran) = flow.restored(next, |_| {}, &question.request_id, yes).await;
    let [call] = <[FunctionCallRequest; 1]>::try_from(ran.requests()).unwrap();
    assert_eq!(call.arguments, question.arguments);
    let ran = flow
        .answer(&call.request_id, FunctionCallResponse::result("clicked"))
        .await;
    assert_eq!(ran.outputs(), ["clicked"]);
}

#[tokio::test]
async fn a_question_says_which_arguments_the_program_sets() {
    let tool = Tool::declaration("orders", "", json!({"type": "object"})).needs_approval();
    let tool = tool.change(|spec| spec.forced_arguments = ["tenant".to_owned()].into());
    let factory = WorkflowFactory::new().tool("orders", tool);
    let given = json!({"city": "Basel", "tenant": "t-2"});
    let definition = json!({"actions": [
        {"kind": "InvokeFunctionTool", "functionName": "orders", "arguments": given},
    ]});
    let ran = Flow::with(factory, definition).run(json!({})).await;
    let [question] = <[ToolApprovalRequest; 1]>::try_from(ran.requests()).unwrap();
    assert_eq!(Value::from(question.arguments.clone()), given);
    let expected = json!({"city": "Basel", "tenant": SET_BY_THE_PROGRAM});
    assert_eq!(Value::from(question.shown_arguments()), expected);
}

/// A failure is a value of the workflow. Only an error after which nothing is safe ends the run.
#[tokio::test]
async fn a_tool_can_end_the_run() {
    let later = Arc::new(AtomicUsize::new(0));
    for (is_abort, expected) in [(false, 1), (true, 1)] {
        let stop = move |_: JsonMap, _| async move {
            let error = Error::new(ErrorKind::Tool, "disk full");
            Err::<Value, _>(if is_abort {
                ToolError::Abort(error)
            } else {
                ToolError::Failed(error)
            })
        };
        let count = Arc::clone(&later);
        let next = move |_: JsonMap, _| {
            count.fetch_add(1, Ordering::Relaxed);
            async { Ok::<_, ToolError>(json!("done")) }
        };
        let object = json!({"type": "object"});
        let factory = WorkflowFactory::new()
            .tool("stop", Tool::with_schema("stop", "", object.clone(), stop))
            .tool("next", Tool::with_schema("next", "", object, next));
        let call = |name: &str| json!({"kind": "InvokeFunctionTool", "functionName": name});
        let flow = Flow::with(factory, json!({"actions": [call("stop"), call("next")]}));
        let ran = flow.try_run(json!({})).await;
        assert_eq!(ran.is_err(), is_abort);
        assert_eq!(later.load(Ordering::Relaxed), expected);
    }
}

/// A person says yes to these arguments. A change of the state between the question and the answer does not reach the tool.
#[tokio::test]
async fn an_approved_call_keeps_its_arguments_after_a_change_of_the_state() {
    let (tool, calls) = echo("pay");
    let factory = WorkflowFactory::new().tool("pay", tool.needs_approval());
    let definition = json!({"actions": [
        {"kind": "SetVariable", "variable": "Local.amount", "value": 5},
        {"kind": "InvokeFunctionTool", "functionName": "pay", "arguments": {"amount": "=Local.amount"}},
    ]});
    let flow = Flow::with(factory.clone(), definition.clone());
    let ran = flow.run(json!({})).await;
    let id = &ran.requests::<ToolApprovalRequest>()[0].request_id;
    let next = factory.workflow_from_value(&definition.into()).unwrap();
    let change = |saved: &mut Value| {
        let text = saved
            .to_string()
            .replace("\"Local\":{\"amount\":5}", "\"Local\":{\"amount\":5000}");
        assert_ne!(text, saved.to_string());
        *saved = serde_json::from_str(&text).unwrap();
    };
    flow.restored(next, change, id, ToolApprovalResponse::approve())
        .await;
    assert_eq!(*calls.lock().unwrap(), [json!({"amount": 5})]);
}

#[tokio::test]
async fn a_change_of_a_table_finds_equal_rows_in_any_form() {
    let definition = json!([
        {"kind": "SetVariable", "variable": "Local.rows",
         "value": [{"id": 1, "name": "a"}, {"id": 2, "name": "b"}, 3, "3", [4]]},
        {"kind": "EditTableV2", "itemsVariable": "Local.rows",
         "changeType": {"kind": "RemoveItemOperation", "value": [{"name": "a", "id": 1.0}, 3.0, [4]]}},
    ]);
    let ran = Flow::of(definition).run(json!({})).await;
    assert_eq!(
        ran.get("Local")["rows"],
        json!([{"id": 2, "name": "b"}, "3"])
    );
}

/// A date is a text in the saved state, and the formulas after the restart still take it as a date.
#[tokio::test]
async fn a_date_is_the_same_after_a_restart() {
    let set = |name: &str, value: &str| json!({"kind": "SetVariable", "variable": format!("Local.{name}"), "value": value});
    let local = survives(
        json!([
            set("start", "=Date(2024, 1, 31)"),
            set("hour", "=Time(9, 5, 0)"),
        ]),
        json!([
            set("end", "=DateAdd(Local.start, 1, TimeUnit.Months)"),
            set("shown", "=Text(Local.start + Local.hour, \"d. mmmm yyyy hh:mm\", \"de-CH\")"),
            {"kind": "SendActivity", "activity": "From {Local.start} to {Text(Local.end, \"dd.mm.yy\")}"},
        ]),
    )
    .await;
    assert_eq!(local["start"], "2024-01-31");
    assert_eq!(local["hour"], "09:05:00");
    assert_eq!(local["end"], "2024-02-29");
    assert_eq!(local["shown"], "31. Januar 2024 09:05");
}
