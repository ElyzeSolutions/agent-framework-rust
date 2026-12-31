//! The YAML workflows of .NET, from the first action to the last.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::{StopToken, Tool};
use agent_framework_declarative::{FunctionCallRequest, FunctionCallResponse, WorkflowFactory};
use agent_framework_testkit::{Logs, in_time};
use agent_framework_workflows::WorkflowEvent;
use futures_util::StreamExt as _;
use serde_json::json;

use crate::support::flow::{Flow, Ran, refused, refused_yaml};
use crate::support::http::Stub;

macro_rules! sample {
    ($name:literal) => {
        include_str!(concat!("../samples/workflows/dotnet/", $name, ".yaml"))
    };
}

fn flow(yaml: &str) -> Flow {
    let factory = WorkflowFactory::new().http_request_handler(Stub::ok("{}"));
    Flow::from(factory.workflow_from_yaml(yaml).unwrap())
}

async fn start(yaml: &str, input: &str) -> Ran {
    flow(yaml).run(input.to_owned()).await
}

/// The ids of the actions that ran.
fn executed(ran: &Ran) -> BTreeSet<String> {
    let events = ran.result.events().iter();
    events.filter_map(done).collect()
}

fn done(event: &WorkflowEvent) -> Option<String> {
    match event {
        WorkflowEvent::ExecutorCompleted { executor_id, .. } => Some(executor_id.to_string()),
        _ => None,
    }
}

#[track_caller]
fn assert_ran(ran: &Ran, yes: &[&str], no: &[&str]) {
    let all = executed(ran);
    for id in yes {
        assert!(all.contains(*id), "{id} did not run: {all:?}");
    }
    for id in no {
        assert!(!all.contains(*id), "{id} ran: {all:?}");
    }
}

/// The id of the trigger is not necessary, as in Python. .NET refuses `BadId.yaml`, too.
#[tokio::test]
async fn invalid_workflow_async() {
    let error = refused_yaml(sample!("BadEmpty")).to_string();
    assert_eq!(error, "Workflow definition must be a dictionary");
    let error = refused_yaml(sample!("BadKind")).to_string();
    assert!(error.contains("must have 'actions' field"), "{error}");
    assert_ran(
        &start(sample!("BadId"), "Test input message").await,
        &["end_all"],
        &[],
    );
}

#[tokio::test]
async fn loop_each_action_async() {
    let ran = start(sample!("LoopEach"), "Test input message").await;
    let expected = [
        "x1 - 0:a", "x2 - 1:b", "x3 - 2:c", "x4 - 3:d", "x5 - 4:e", "x6 - 5:f",
    ];
    assert_eq!(ran.outputs(), expected);
    assert_ran(
        &ran,
        &["set_variable_inner", "send_activity_inner", "end_all"],
        &[],
    );
}

#[tokio::test]
async fn loop_break_action_async() {
    let ran = start(sample!("LoopBreak"), "Test input message").await;
    let inner = ["set_variable_inner", "send_activity_inner"];
    assert_ran(&ran, &["break_loop_now", "end_all"], &inner);
    let breaks = ran.result.events().iter().filter_map(done);
    assert_eq!(breaks.filter(|id| id == "break_loop_now").count(), 1);
}

#[tokio::test]
async fn loop_continue_action_async() {
    let ran = start(sample!("LoopContinue"), "Test input message").await;
    let inner = ["set_variable_inner", "send_activity_inner"];
    assert_ran(&ran, &["continue_loop_now", "end_all"], &inner);
    let rounds = ran.result.events().iter().filter_map(done);
    assert_eq!(rounds.filter(|id| id == "continue_loop_now").count(), 6);
}

#[tokio::test]
async fn end_conversation_action_async() {
    let ran = start(sample!("EndConversation"), "Test input message").await;
    assert_ran(&ran, &["end_all"], &["send_activity_1"]);
    assert_eq!(ran.outputs(), [""; 0]);
}

#[tokio::test]
async fn goto_action_async() {
    let ran = start(sample!("Goto"), "Test input message").await;
    let never = ["send_activity_1", "send_activity_2", "send_activity_3"];
    assert_ran(&ran, &["goto_end", "end_all"], &never);
}

#[tokio::test]
async fn condition_action_async() {
    for (input, said) in [("12", "EVEN"), ("37", "ODD")] {
        let ran = start(sample!("Condition"), input).await;
        assert_eq!(ran.outputs(), [said, "All done!"]);
    }
}

#[tokio::test]
async fn condition_action_with_else_async() {
    for (input, said) in [("12", "EVEN"), ("37", "ODD")] {
        let ran = start(sample!("ConditionElse"), input).await;
        assert_eq!(ran.outputs(), [said, "All done!"]);
    }
}

#[tokio::test]
async fn condition_action_with_fall_through_async() {
    let even = start(sample!("ConditionFallThrough"), "12").await;
    assert_eq!(even.outputs(), ["All done!"]);
    let odd = start(sample!("ConditionFallThrough"), "37").await;
    assert_eq!(odd.outputs(), ["ODD", "All done!"]);
}

#[tokio::test]
async fn execute_action_async() {
    let input = "Test input message";
    let samples = [
        ("end_all", sample!("CancelWorkflow"), json!({})),
        ("end_all", sample!("EndWorkflow"), json!({})),
        (
            "parse_var",
            sample!("ParseValue"),
            json!({"MySource": "42", "MyVar": 42}),
        ),
        (
            "parse_var",
            sample!("ParseValueList"),
            json!({
                "MySource": "[\"apple\",\"banana\",\"cat\"]",
                "MyVar": ["apple", "banana", "cat"],
            }),
        ),
        (
            "activity_input",
            sample!("SendActivity"),
            json!({"TestValue": input}),
        ),
        ("set_var", sample!("SetVariable"), json!({"TestVar": 3})),
        (
            "set_text",
            sample!("SetTextVariable"),
            json!({"TestVar": "Test content"}),
        ),
        ("clear_all", sample!("ClearAllVariables"), json!({})),
        (
            "activity_input",
            sample!("MixedScopes"),
            json!({"TestValue": input}),
        ),
        (
            "end_when_match",
            sample!("CaseInsensitive"),
            json!({"TestValue1": 3, "TestValue2": 4}),
        ),
    ];
    for (id, yaml, variables) in samples {
        let ran = start(yaml, input).await;
        assert_ran(&ran, &[id], &["send_activity_1", "activity_error"]);
        assert_eq!(ran.get("Local"), &variables, "{yaml}");
        if id == "activity_input" {
            assert_eq!(ran.outputs(), [format!("Input: \"{input}\"")]);
        }
    }
    // YAML does not allow `: ` in a value without quotation marks. .NET reads it, Python and this crate do not.
    for (yaml, formula) in [
        (sample!("EditTable"), "=[{id: 3}]"),
        (sample!("EditTableV2"), "=[{id: 3}]"),
    ] {
        let error = refused_yaml(yaml).to_string();
        assert!(error.contains("line 11"), "{error}");
        let yaml = yaml.replace(formula, &format!("'{formula}'"));
        let yaml = yaml.replace("={id: 7}", "'={id: 7}'");
        let ran = start(&yaml, input).await;
        assert_ran(&ran, &["edit_var"], &[]);
        assert_eq!(ran.get("Local.MyTable"), &json!([{"id": 3}, {"id": 7}]));
    }
    let ran = start(sample!("ResetVariable"), input).await;
    assert_eq!(ran.get("Local.MyVar"), &json!(null));
    let http = Stub::ok("{\"found\": true}");
    let factory = WorkflowFactory::new().http_request_handler(http.clone());
    let flow = Flow::from(factory.workflow_from_yaml(sample!("HttpRequest")).unwrap());
    let ran = flow.run("7".to_owned()).await;
    assert_eq!(ran.get("Local.HttpResult"), &json!({"found": true}));
    assert_eq!(http.one().url, "https://api.example.test/items/7");
}

#[tokio::test]
async fn batch_assignment_provides_values_to_next_action_async() {
    let assignments = json!([
        {"variable": "Local.Item", "value": "notebook"},
        {"variable": "Local.Quantity", "value": "=2 + 3"},
    ]);
    let flow = Flow::of(json!([
        {"kind": "SetMultipleVariables", "assignments": assignments},
        {"kind": "SendActivity", "activity": "{Local.Item}: {Local.Quantity}"},
    ]));
    assert_eq!(
        flow.run("start".to_owned()).await.outputs(),
        ["notebook: 5"]
    );
}

#[tokio::test]
async fn function_tool_resumes_with_captured_result_async() {
    let tool = Tool::declaration(
        "lookup_stock",
        "Stock of an item",
        json!({"type": "object"}),
    );
    let definition = json!({"actions": [
        {
            "kind": "InvokeFunctionTool",
            "id": "lookup_stock",
            "functionName": "lookup_stock",
            "conversationId": "=System.ConversationId",
            "arguments": {"item": "notebook"},
            "output": {"autoSend": false, "result": "Local.Availability"},
        },
        {"kind": "SendActivity", "activity": "Availability: {Local.Availability}"},
    ]});
    let flow = Flow::with(
        WorkflowFactory::new().tool("lookup_stock", tool),
        definition,
    );
    let ran = flow.run("start".to_owned()).await;
    assert_eq!(ran.outputs(), [""; 0]);
    let [call] = <[FunctionCallRequest; 1]>::try_from(ran.requests()).unwrap();
    assert_eq!(call.function_name, "lookup_stock");
    assert_eq!(call.arguments["item"], "notebook");
    let answer = FunctionCallResponse::result("in stock");
    let ran = flow.answer(&call.request_id, answer).await;
    assert_eq!(ran.requests::<FunctionCallRequest>().len(), 0);
    assert_eq!(ran.outputs(), ["Availability: in stock"]);
}

/// The build skips the action with a warning. A definition with no other action gives no workflow, as in Python.
#[test]
fn unsupported_action() {
    for kind in [
        "ActivateExternalTrigger",
        "AdaptiveCardPrompt",
        "BeginDialog",
        "CSATQuestion",
        "EmitEvent",
        "InvokeConnectorAction",
        "InvokeFlowAction",
        "OAuthInput",
        "RepeatDialog",
        "ReplaceDialog",
        "SearchKnowledgeSources",
        "UnknownDialogAction",
    ] {
        let logs = Logs::start();
        let bad = json!({"kind": kind, "id": "action_bad"});
        let flow = Flow::of(json!([bad, {"kind": "EndWorkflow", "id": "end"}]));
        assert!(!flow.ids().contains(&"action_bad"));
        let warnings = logs.warnings().join("\n");
        assert!(
            warnings.contains(kind) && warnings.contains("action_bad"),
            "{warnings}"
        );
        let error = refused(&json!({"actions": [bad]})).to_string();
        assert!(error.contains("Failed to create any executors"), "{error}");
    }
}

#[tokio::test]
async fn cancel_actions_stop_following_siblings_async() {
    for kind in ["CancelDialog", "CancelAllDialogs"] {
        let flow = Flow::of(json!([
            {"kind": "SendActivity", "activity": "Before cancellation"},
            {"kind": kind, "id": "cancel"},
            {"kind": "SendActivity", "activity": "After cancellation"},
        ]));
        let ran = flow.run("start".to_owned()).await;
        assert_eq!(ran.outputs(), ["Before cancellation"]);
        assert_ran(&ran, &["cancel"], &[]);
    }
}

/// Stops the run while the first round of the loop runs.
#[tokio::test]
async fn cancel_run_async() {
    let flow = flow(sample!("LoopEach"));
    let stop = StopToken::new();
    let run = flow
        .workflow
        .run("Test input message".to_owned())
        .stop(&stop);
    let mut events = run.stream();
    let mut seen = Vec::new();
    while let Some(event) = in_time(events.next()).await {
        let Ok(event) = event else { break };
        if done(&event).is_some_and(|id| id == "set_variable_inner") {
            stop.stop("enough");
        }
        seen.extend(done(&event));
    }
    let rounds = seen.iter().filter(|id| *id == "set_variable_inner").count();
    assert_eq!(rounds, 1, "{seen:?}");
    assert!(!seen.contains(&"end_all".to_owned()), "{seen:?}");
}

/// Numbers have one form on every machine.
#[tokio::test]
async fn declarative_workflow_execution_uses_invariant_culture_for_formulas_and_number_parsing_async()
 {
    let flow = Flow::of(json!([
        {"kind": "ParseValue", "variable": "Local.Price", "value": "=\"3.14\"", "valueType": "Number"},
        {"kind": "SetVariable", "variable": "Local.Max", "value": "=Max(1, 2)"},
        {"kind": "SendActivity", "activity": "Max is {Local.Max}"},
    ]));
    let ran = flow.run("start".to_owned()).await;
    assert_eq!(ran.get("Local").to_string(), r#"{"Max":2,"Price":3.14}"#);
    assert_eq!(ran.outputs(), ["Max is 2"]);
}

mod environment {
    use agent_framework_core::Environment;
    use agent_framework_declarative::AllowedValues;

    use super::*;

    fn read(name: &str) -> serde_json::Value {
        json!({"kind": "SetVariable", "variable": format!("Local.{name}"), "value": format!("=Env.{name}")})
    }

    #[tokio::test]
    async fn build_only_initializes_allowed_referenced_environment_variables_async() {
        let logs = Logs::start();
        let values = Environment::empty()
            .with("AllowedConfig", "allowed-value")
            .with("HiddenConfig", "hidden-value");
        let allowed = AllowedValues::none().allow(&values, ["AllowedConfig", "MissingConfig"]);
        let factory = WorkflowFactory::new().allowed_values(allowed);
        let actions = json!([
            read("AllowedConfig"),
            read("HiddenConfig"),
            read("MissingConfig")
        ]);
        let flow = Flow::with(factory, json!({"actions": actions}));
        let ran = flow.run(String::new()).await;
        let expected = json!({
            "AllowedConfig": "allowed-value",
            "HiddenConfig": null,
            "MissingConfig": null,
        });
        assert_eq!(ran.get("Local"), &expected);
        assert!(!format!("{:?}", logs.lines()).contains("-value"));
        assert!(!format!("{:?}", Arc::new(flow.workflow)).contains("allowed-value"));
    }
}
