use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message};
use agent_framework_workflows::{DataValue, WorkflowEvent};

fn event(data: DataValue) -> WorkflowEvent {
    WorkflowEvent::Intermediate {
        executor_id: "test".into(),
        data,
    }
}

fn hello() -> DataValue {
    DataValue::new(AgentResponse::from(Message::assistant("Hello")))
}

#[test]
fn test_workflow_event_with_agent_response_data_type() {
    let event = event(hello());
    let response: &AgentResponse = event.data().unwrap().downcast_ref().unwrap();
    assert_eq!(response.text(), "Hello");
}

#[test]
fn test_workflow_event_with_agent_response_update_data_type() {
    let event = event(DataValue::new(AgentResponseUpdate::default()));
    let update = event.data().unwrap().downcast_ref::<AgentResponseUpdate>();
    assert!(update.is_some());
}

#[test]
fn test_workflow_event_repr() {
    let text = format!("{:?}", event(hello()));
    assert!(text.contains("Intermediate"), "{text}");
    assert!(text.contains("executor_id: \"test\""), "{text}");
    assert!(text.contains("data: DataValue(agent_response)"), "{text}");
}
