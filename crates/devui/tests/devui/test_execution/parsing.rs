//! How the input of a request becomes the input of a workflow.

use agent_framework_core::types::Message;
use agent_framework_devui::entity::select_input_type;
use agent_framework_devui::input::{read_answers, read_workflow_input};
use agent_framework_workflows::{DataType, Workflow, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::one_step;
use crate::helpers::sequential_workflow;

fn read<T: WorkflowData>(workflow: &Workflow, input: &Value) -> Option<T> {
    let value = read_workflow_input(input, &workflow.input_types(), None);
    value.unwrap().get()
}

#[test]
fn test_executor_get_start_executor_message_types() {
    let (workflow, _) = sequential_workflow();
    let types = workflow.input_types();
    assert!(types.contains(&String::data_type()), "{types:?}");
}

#[test]
fn test_executor_select_primary_input_prefers_string() {
    let kinds = [DataType::named("placeholder"), String::data_type()];
    assert_eq!(select_input_type(&kinds), Some(String::data_type()));
}

#[test]
fn test_executor_parse_structured_extracts_input_for_string_workflow() {
    let workflow = one_step(|text: String| format!("Got: {text}"));
    let read = read::<String>(&workflow, &json!({ "input": "hello" }));
    assert_eq!(read.as_deref(), Some("hello"));
}

#[test]
fn test_executor_parse_raw_string_for_string_workflow() {
    let workflow = one_step(|text: String| format!("Got: {text}"));
    let read = read::<String>(&workflow, &json!("hi there"));
    assert_eq!(read.as_deref(), Some("hi there"));
}

/// An executor with an agent takes one message and also a list of messages. The text becomes a message of the user.
#[test]
fn test_executor_parse_converts_to_chat_message_for_sequential_workflow() {
    let (workflow, _) = sequential_workflow();
    let value = read_workflow_input(&json!("hello"), &workflow.input_types(), None).unwrap();
    let one = value.get::<Message>().map(|message| vec![message]);
    let messages = one.or_else(|| value.get::<Vec<Message>>());
    assert_eq!(messages, Some(vec![Message::user("hello")]));
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WorkflowInput {
    input: String,
    metadata: Option<Value>,
}

impl WorkflowData for WorkflowInput {
    fn data_type() -> DataType {
        DataType::named("workflow_input")
    }
}

#[test]
fn test_executor_parse_stringified_json_workflow_input() {
    let workflow = one_step(|data: WorkflowInput| format!("Got: {}", data.input));
    let input = json!({ "input": "testing!", "metadata": { "key": "value" } });
    let read = read::<WorkflowInput>(&workflow, &input.to_string().into());
    let expected = WorkflowInput {
        input: "testing!".to_owned(),
        metadata: Some(json!({ "key": "value" })),
    };
    assert_eq!(read, Some(expected));
}

#[test]
fn test_extract_workflow_hil_responses_handles_stringified_json() {
    let input = |id: &str, answer: &str| {
        let part = json!({ "type": "workflow_hil_response", "responses": { id: answer } });
        json!([{ "type": "message", "content": [part] }])
    };
    let answers = read_answers(&input("req_1", "spam").to_string().into()).unwrap();
    assert_eq!(Value::Object(answers), json!({ "req_1": "spam" }));
    let answers = read_answers(&input("req_2", "ham")).unwrap();
    assert_eq!(Value::Object(answers), json!({ "req_2": "ham" }));
    assert!(read_answers(&json!("plain text")).is_none());
    assert!(read_answers(&json!({ "email": "test" })).is_none());
}
