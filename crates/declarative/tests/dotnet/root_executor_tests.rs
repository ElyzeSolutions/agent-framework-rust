//! The variables of a run in a new process, and in a second run.

use std::sync::Arc;

use agent_framework_core::Environment;
use agent_framework_declarative::{AllowedValues, ExternalInputResponse, WorkflowFactory};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, STATE, after};

fn ask() -> Json {
    json!({"kind": "Question", "question": {"text": "Go on?"}, "variable": "Local.Answer"})
}

fn flow(factory: WorkflowFactory, actions: &Json) -> Flow {
    Flow::with(factory, json!({"name": "root", "actions": actions}))
}

fn yes() -> ExternalInputResponse {
    ExternalInputResponse::text("yes")
}

#[tokio::test]
async fn resume_async_restores_action_written_values_async() {
    let actions = after(
        json!({
            "Local.Text": "action-value",
            "Global.Number": "=0.1",
            "Local.item": "small",
            "Local.ITEM": {"rows": [1, null]},
        }),
        json!([ask()]),
    );
    let first = flow(WorkflowFactory::new(), &actions);
    let ran = first.run(json!({})).await;
    let id = &ran.questions()[0].request_id;
    let next = flow(WorkflowFactory::new(), &actions).workflow;
    let (_, after) = first.restored(next, |_| (), id, yes()).await;
    let expected = json!({
        "Text": "action-value",
        "item": "small",
        "ITEM": {"rows": [1, null]},
        "Answer": "yes",
    });
    assert_eq!(after.get("Local"), &expected);
    assert_eq!(after.get("Custom.Global.Number").to_string(), "0.1");
    assert_eq!(
        after.get("System.ConversationId"),
        ran.get("System.ConversationId")
    );
}

/// The program that goes on decides again which values it allows. A saved run has none of them.
#[tokio::test]
async fn resume_async_restores_allowlisted_environment_values_async() {
    let environment = Environment::empty().with("SETTING", "configured");
    let factory = |name: &str| {
        let allowed = AllowedValues::none().allow(&environment, [name]);
        WorkflowFactory::new().allowed_values(allowed)
    };
    let read = json!({"kind": "SetVariable", "variable": "Local.Value", "value": "=Env.SETTING"});
    let actions = json!([ask(), read]);
    for (name, expected) in [("SETTING", json!("configured")), ("OTHER", Json::Null)] {
        let first = flow(factory("SETTING"), &actions);
        let ran = first.run(json!({})).await;
        assert!(!ran.state.to_string().contains("configured"));
        let id = &ran.questions()[0].request_id;
        let next = flow(factory(name), &actions).workflow;
        let (_, after) = first.restored(next, |_| (), id, yes()).await;
        assert_eq!(after.get("Local.Value"), &expected, "{name}");
    }
}

/// A second run of the same workflow begins without the variables of the first one.
#[tokio::test]
async fn reset_async_restores_initial_formula_state_async() {
    let count =
        json!({"kind": "SetVariable", "variable": "Local.Count", "value": "=Local.Count + 1"});
    let global =
        json!({"kind": "SetVariable", "variable": "Global.Count", "value": "=Global.Count + 1"});
    let flow = Flow::of(json!([count, global]));
    let first = flow.run(json!({})).await;
    let second = flow.run(json!({})).await;
    for ran in [&first, &second] {
        assert_eq!(ran.get("Local.Count"), 1);
        assert_eq!(ran.get("Custom.Global.Count"), 1);
    }
    assert_ne!(
        first.get("System.ConversationId"),
        second.get("System.ConversationId")
    );
}

/// The same workflow goes back to one checkpoint two times. Each time the values are the ones of that moment: nothing of a later step stays,
/// and the program gives the environment again.
#[tokio::test]
async fn restore_checkpoint_async_reloads_formula_session_on_every_load_async() {
    let environment = Environment::empty().with("SETTING", "configured");
    let allowed = AllowedValues::none().allow(&environment, ["SETTING"]);
    let text = "=Local.Text & \" [\" & Global.Later & \"] \" & Env.SETTING";
    let say = json!({"kind": "SendActivity", "activity": text});
    let actions = after(
        json!({"Local.Text": "root-value"}),
        json!([
            say,
            {"kind": "SetVariable", "variable": "Local.Text", "value": "action-value"},
            {"kind": "SetVariable", "variable": "Global.Later", "value": "later"},
            {"kind": "CreateConversation", "conversationId": "Local.Other"},
            say,
        ]),
    );
    let flow = flow(WorkflowFactory::new().allowed_values(allowed), &actions);
    let first = flow.run(json!({})).await;
    let outputs = [
        "root-value [] configured",
        "action-value [later] configured",
    ];
    assert_eq!(first.outputs(), outputs);
    let saved = flow.storage.list(flow.workflow.name()).await.unwrap();
    let early = saved.iter().find(|one| {
        let state = one.state.get(STATE);
        state.is_some_and(|state| state["Local"] == json!({"Text": "root-value"}))
    });
    let early = early.unwrap();
    let conversation = &early.state[STATE]["System"]["ConversationId"];
    for _ in 0..2 {
        let run = flow.workflow.resume().checkpoint(&early.checkpoint_id);
        let storage = Arc::<InMemoryCheckpointStorage>::clone(&flow.storage);
        let result = in_time(run.storage(storage).into_future()).await.unwrap();
        assert_eq!(result.outputs::<String>(), outputs);
        let last = flow.storage.latest(flow.workflow.name()).await.unwrap();
        let last = last.unwrap();
        assert_eq!(&last.state[STATE]["System"]["ConversationId"], conversation);
        let talks = last.state[STATE]["System"]["conversations"].as_object();
        assert_eq!(talks.unwrap().len(), 2, "no conversation of the run before");
    }
}
