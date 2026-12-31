//! The cards of workflows. The module path has one more step than the Python file, and the names are the same.

use agent_framework_a2a::{a2a_from_workflow, a2a_to_workflow};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{
    Context, DataType, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct StructuredInput {
    value: String,
}

impl WorkflowData for StructuredInput {
    fn data_type() -> DataType {
        DataType::named("structured_input")
    }
}

fn workflow(start: &Executor, name: &str, description: &str) -> Workflow {
    let builder = WorkflowBuilder::new(start).output_from([start]);
    builder.name(name).description(description).build().unwrap()
}

fn card_of(workflow: &Workflow) -> CardBuilder {
    CardBuilder::of_workflow(workflow, "1.0.0").interface(interface())
}

/// The modes come from the card, so there is no conversion before somebody knows them, and Python's error for it does not exist.
#[tokio::test]
async fn test_workflow_card_infers_json_input_and_text_output_modes() {
    let start = Executor::function(
        "structured",
        |input: StructuredInput, ctx: Context<(), String>| async move {
            ctx.output(input.value);
            Ok(())
        },
    );
    let text = "Processes structured input.";
    let workflow = workflow(&start.unwrap(), "Structured Workflow", text);
    let card = card_of(&workflow).build().await.unwrap();
    assert_eq!(card.name, "Structured Workflow");
    assert_eq!(card.description, text);
    assert_eq!(card.default_input_modes, ["application/json"]);
    assert_eq!(card.default_output_modes, ["text"]);

    let modes = Modes::new(card.default_input_modes).unwrap();
    let part = Part::data(json!({"value": "hello"}));
    let message = WireMessage::new(Role::User, vec![part]);
    let input = a2a_to_workflow(&message, &workflow, Some(&modes)).unwrap();
    let expected = StructuredInput {
        value: "hello".to_owned(),
    };
    assert_eq!(input.get::<StructuredInput>(), Some(expected));

    let result = in_time(workflow.run(input).into_future()).await.unwrap();
    let modes = Modes::new(card.default_output_modes).unwrap();
    for modes in [None, Some(&modes)] {
        let parts = a2a_from_workflow(&result, modes).unwrap();
        assert_eq!(parts, [Part::text("hello")]);
    }
}

#[tokio::test]
async fn test_workflow_card_allows_explicit_modes_for_unsupported_types() {
    let start = Executor::function(
        "custom",
        |input: Value, ctx: Context<(), Value>| async move {
            ctx.output(input);
            Ok(())
        },
    );
    let text = "Processes a custom protocol value.";
    let workflow = workflow(&start.unwrap(), "Custom Workflow", text);
    let error = card_of(&workflow).build().await.unwrap_err();
    assert!(error.message().contains("Cannot infer"), "{error}");

    let custom = ["application/x-custom"];
    let card = card_of(&workflow).input_modes(custom).output_modes(custom);
    let card = card.build().await.unwrap();
    assert_eq!(card.default_input_modes, custom);
    assert_eq!(card.default_output_modes, custom);
}

#[tokio::test]
async fn test_workflow_card_requires_one_input_type() {
    let start = Executor::builder("multiple")
        .on(|text: String, ctx: Context<(), String>| async move {
            ctx.output(text);
            Ok(())
        })
        .on(|number: i64, ctx: Context<(), String>| async move {
            ctx.output(number.to_string());
            Ok(())
        });
    let workflow = workflow(&start.build().unwrap(), "Multiple", "Multiple inputs.");
    let error = card_of(&workflow).build().await.unwrap_err();
    assert!(error.message().contains("exactly one"), "{error}");
}
