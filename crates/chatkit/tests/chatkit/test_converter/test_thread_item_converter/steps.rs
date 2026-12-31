use agent_framework_chatkit::types::{
    AssistantMessageContent, AssistantMessageItem, ClientToolCallItem, ClientToolCallStatus,
    EndOfTurnItem, TaskItem, WidgetItem, Workflow, WorkflowItem,
};

use super::*;

fn steps_of(tasks: Vec<Task>) -> Vec<Message> {
    let workflow = Workflow {
        kind: "custom".to_owned(),
        tasks,
        ..Workflow::default()
    };
    let workflow = WorkflowItem::new(workflow);
    let item = item("wf_1", workflow.clone());
    ThreadItemConverter::new().workflow_to_input(&item, &workflow)
}

fn step_of(task: Task) -> Vec<Message> {
    let task = TaskItem::new(task);
    let item = item("task_1", task.clone());
    ThreadItemConverter::new().task_to_input(&item, &task)
}

#[test]
fn test_task_to_input() {
    let messages = step_of(step("Analysis", "Analyzed the data"));
    let expected = "A message was displayed to the user that the following task was performed:\n\
                    <Task>\nAnalysis: Analyzed the data\n</Task>";
    assert_eq!(messages, [Message::user(expected)]);
}

#[test]
fn test_task_to_input_no_custom_task() {
    assert_eq!(step_of(thought()), []);
}

#[test]
fn test_workflow_to_input() {
    let tasks = vec![step("Step 1", "First step"), step("Step 2", "Second step")];
    let messages = steps_of(tasks);
    assert_eq!(messages.len(), 2);
    assert!(messages[0].text().contains("Step 1: First step"));
    assert!(messages[1].text().contains("Step 2: Second step"));
}

#[test]
fn test_workflow_to_input_skips_non_custom_tasks() {
    let empty = CustomTask::default().into();
    let messages = steps_of(vec![thought(), empty, step("Step", "Done")]);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].text().contains("Step: Done"));
}

#[test]
fn test_workflow_to_input_empty() {
    assert_eq!(steps_of(Vec::new()), []);
}

#[test]
fn test_widget_to_input() {
    let hello = json!({"type": "Text", "value": "Hello"});
    let widget = WidgetItem {
        widget: map(json!({"type": "Card", "key": "card1", "children": [hello]})),
        copy_text: None,
    };
    let item = item("widget_1", widget.clone());
    let messages = ThreadItemConverter::new().widget_to_input(&item, &widget);
    let expected = r#"The following graphical UI widget (id: widget_1) was displayed to the user:{"children":[{"type":"Text","value":"Hello"}],"key":"card1","type":"Card"}"#;
    assert_eq!(messages, [Message::user(expected)]);
}

#[tokio::test]
async fn test_assistant_message_to_input_handles_empty_and_text_content() {
    let converter = ThreadItemConverter::new();
    let empty = AssistantMessageItem::default();
    let content = ["Hello", " world"].map(AssistantMessageContent::new);
    let full = AssistantMessageItem {
        content: content.to_vec(),
    };
    let place = item("assistant_1", full.clone());
    let messages = converter.assistant_message_to_input(&place, &full).await;
    assert_eq!(messages.unwrap(), [Message::assistant("Hello world")]);
    let messages = converter.assistant_message_to_input(&place, &empty).await;
    assert_eq!(messages.unwrap(), []);
}

#[tokio::test]
async fn test_client_tool_call_to_input_handles_pending_and_completed() {
    let converter = ThreadItemConverter::new();
    let pending = ClientToolCallItem {
        call_id: "call_pending".to_owned(),
        name: "get_weather".to_owned(),
        arguments: map(json!({"location": "SEA"})),
        ..ClientToolCallItem::default()
    };
    let completed = ClientToolCallItem {
        status: ClientToolCallStatus::Completed,
        call_id: "call_done".to_owned(),
        output: Some(json!({"temperature": 72})),
        ..pending.clone()
    };
    let place = item("tool", pending.clone());
    let messages = converter.client_tool_call_to_input(&place, &pending).await;
    assert_eq!(messages.unwrap(), []);

    let messages = converter
        .client_tool_call_to_input(&place, &completed)
        .await;
    let messages = messages.unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].role, Role::ASSISTANT);
    let ContentKind::FunctionCall(call) = &messages[0].contents[0].kind else {
        panic!("not a call: {messages:?}");
    };
    assert_eq!(call.arguments_map(), map(json!({"location": "SEA"})));
    assert_eq!(call.call_id, "call_done");
    assert_eq!(messages[1].role, Role::TOOL);
    let ContentKind::FunctionResult(result) = &messages[1].contents[0].kind else {
        panic!("not a result: {messages:?}");
    };
    let output: Value = serde_json::from_str(result.text()).unwrap();
    assert_eq!(output, json!({"temperature": 72}));
    assert_eq!(result.call_id, "call_done");
}

#[tokio::test]
async fn test_end_of_turn_to_input_returns_none() {
    let end = EndOfTurnItem {};
    let place = item("end_1", end);
    let messages = ThreadItemConverter::new()
        .end_of_turn_to_input(&place, &end)
        .await;
    assert_eq!(messages.unwrap(), []);
}
