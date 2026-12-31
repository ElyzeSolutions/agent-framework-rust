//! Python: `devui/tests/devui/test_checkpoints.py`.

mod test_checkpoint_conversation_manager;
mod test_checkpoint_storage;
mod test_integration;

use agent_framework_core::types::JsonMap;
use agent_framework_devui::conversation::{Conversation, Conversations};
use agent_framework_workflows::{
    Context, Executor, Memory, Workflow, WorkflowBuilder, WorkflowCheckpoint,
};
use serde_json::{Value, json};

/// A workflow that asks a person.
fn workflow() -> Workflow {
    let value = Memory::new(String::new());
    let kept = value.clone();
    let build = Executor::builder("test_executor").keep("value", &value);
    let build = build.on(move |text: String, ctx: Context| {
        value.set(text.clone());
        async move {
            ctx.ask::<_, String>(format!("Approve {text}?"));
            Ok(())
        }
    });
    let build = build.on_answer(move |_: String, answer: String, ctx: Context<(), String>| {
        let value = kept.get();
        async move {
            let yes = answer.to_lowercase() == "yes";
            let state = if yes { "approved" } else { "rejected" };
            ctx.output(format!("{value}_{state}"));
            Ok(())
        }
    });
    let start = build.build().unwrap();
    let workflow = WorkflowBuilder::new(&start).name("Test Workflow");
    let workflow = workflow.description("Test checkpoint behavior");
    workflow.build().unwrap()
}

/// A session of a workflow with this id.
fn session(all: &Conversations, id: &str) -> Conversation {
    let facts = json!({ "entity_id": "test_entity", "type": "workflow_session" });
    let facts: JsonMap = facts.as_object().unwrap().clone();
    all.create(facts, Some(id.to_owned()))
}

/// A checkpoint of the workflow with this state.
fn checkpoint(workflow: &Workflow, state: Value) -> WorkflowCheckpoint {
    let mut checkpoint = WorkflowCheckpoint::new(workflow.name(), workflow.signature_hash());
    checkpoint.state = serde_json::from_value(state).unwrap();
    checkpoint
}
