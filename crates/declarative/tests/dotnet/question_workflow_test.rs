//! A question with a list of choices. After each answer a new process goes on from the checkpoint.

use agent_framework_declarative::WorkflowFactory;
use agent_framework_workflows::Workflow;
use serde_json::json;

use crate::support::flow::{Flow, say};

fn workflow() -> Workflow {
    let yaml = include_str!("../samples/workflows/dotnet/QuestionClosedList.yaml");
    WorkflowFactory::new().workflow_from_yaml(yaml).unwrap()
}

/// The outputs after these answers, and how many times the workflow asked.
async fn run(answers: &[&str]) -> (Vec<String>, usize) {
    let mut flow = Flow::from(workflow());
    let mut ran = flow.run("start".to_owned()).await;
    let (mut outputs, mut asked) = (ran.outputs(), 0);
    for answer in answers {
        let question = ran.questions().remove(0);
        assert_eq!(
            question.metadata["choices"],
            json!([
                {"value": "option-1", "label": "red"},
                {"value": "option-2", "label": "yello"},
            ])
        );
        asked += 1;
        (flow, ran) = flow
            .restored(workflow(), |_| {}, &question.request_id, say(answer))
            .await;
        outputs.extend(ran.outputs());
    }
    assert_eq!(ran.questions().len(), 0);
    (outputs, asked)
}

#[tokio::test]
async fn question_closed_list_captures_selected_item_async() {
    for (answer, expected) in [
        ("red", "option-1"),
        ("Crimson", "option-1"),
        (" YELLO ", "option-2"),
        ("option-2", "option-2"),
    ] {
        let (outputs, asked) = run(&[answer]).await;
        assert_eq!(outputs, [format!("Selected: \"{expected}\"")]);
        assert_eq!(asked, 1);
    }
}

#[tokio::test]
async fn question_closed_list_reprompts_on_unknown_item_async() {
    let (outputs, asked) = run(&["purple", "red"]).await;
    let expected = [
        "Please pick one of the listed colors.",
        "Selected: \"option-1\"",
    ];
    assert_eq!(outputs, expected);
    assert_eq!(asked, 2);
}

#[tokio::test]
async fn question_closed_list_assigns_default_after_repeat_count_async() {
    let (outputs, asked) = run(&["purple", "blue"]).await;
    let invalid = "Please pick one of the listed colors.";
    let expected = [
        invalid,
        invalid,
        "No valid color selected, using the default.",
        "Selected: \"option-2\"",
    ];
    assert_eq!(outputs, expected);
    assert_eq!(asked, 2);
}
