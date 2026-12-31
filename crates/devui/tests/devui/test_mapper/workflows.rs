//! The events of a workflow itself.

use agent_framework_core::types::{AgentResponseUpdate, Content, JsonMap, Message};
use agent_framework_testkit::agent_update;
use agent_framework_workflows::{
    DataValue, ErrorDetails, EventOrigin, RequestInfo, RunState, WorkflowData, WorkflowEvent,
};
use serde_json::{Value, json};

use super::mapper;
use crate::helpers::output;
use crate::site::{of_type, types};

fn events_of(event: &WorkflowEvent) -> Vec<Value> {
    mapper().workflow(event, None)
}

fn intermediate(id: &str, data: impl WorkflowData) -> WorkflowEvent {
    WorkflowEvent::Intermediate {
        executor_id: id.into(),
        data: data.into_value(),
    }
}

/// An update of an agent of a Magentic workflow.
fn magentic(text: &str, author: &str, facts: &Value) -> AgentResponseUpdate {
    let mut update = agent_update(None, vec![Content::text(text)]);
    update.author_name = Some(author.to_owned());
    update.additional_properties = facts.as_object().cloned();
    update
}

fn only_text(events: &[Value]) -> &str {
    let texts = of_type(events, "response.output_text.delta");
    assert_eq!(texts.len(), 1);
    texts[0]["delta"].as_str().unwrap()
}

fn is_from(holder: &Value, kind: &str, output_kind: &str, executor: &str) {
    let expected = json!({
        "workflow_event_type": kind,
        "workflow_output_kind": output_kind,
        "executor_id": executor,
    });
    assert_eq!(holder["metadata"], expected);
}

#[test]
fn test_workflow_started_event() {
    let events = events_of(&WorkflowEvent::Started);
    assert_eq!(types(&events), ["response.created", "response.in_progress"]);
}

#[test]
fn test_workflow_status_event() {
    let state = RunState::InProgress;
    let events = events_of(&WorkflowEvent::Status { state });
    assert_eq!(types(&events), ["response.trace.completed"]);
    assert_eq!(events[0]["data"]["data"]["state"], "IN_PROGRESS");
}

#[test]
fn test_magentic_executor_event_with_agent_delta_metadata() {
    let facts = json!({ "magentic_event_type": "agent_delta", "agent_id": "writer_agent" });
    let update = magentic("Hello from agent", "Writer", &facts);
    let events = events_of(&intermediate("magentic_executor", update));
    assert_eq!(only_text(&events), "Hello from agent");
}

#[test]
fn test_magentic_orchestrator_message_event() {
    let facts = json!({
        "magentic_event_type": "orchestrator_message",
        "orchestrator_message_kind": "task_ledger",
        "orchestrator_id": "magentic_orchestrator",
    });
    let text = "Planning: First, the writer will create content...";
    let update = magentic(text, "Orchestrator", &facts);
    let events = events_of(&intermediate("magentic_orchestrator", update));
    assert!(only_text(&events).contains("Planning:"));
}

#[test]
fn test_magentic_events_use_same_event_class_as_other_workflows() {
    let regular = magentic("Regular workflow response", "Writer", &json!({}));
    let facts = json!({ "magentic_event_type": "agent_delta" });
    let special = magentic("Magentic workflow response", "Writer", &facts);
    let regular = events_of(&intermediate("regular_executor", regular));
    let special = events_of(&intermediate("magentic_executor", special));
    assert_eq!(types(&regular), types(&special));
    assert_eq!(only_text(&regular), "Regular workflow response");
    assert_eq!(only_text(&special), "Magentic workflow response");
}

#[test]
fn test_workflow_output_event() {
    let events = events_of(&output(
        "final_executor",
        "Final workflow output".to_owned(),
    ));
    assert_eq!(types(&events), ["response.output_item.added"]);
    let item = &events[0]["item"];
    assert_eq!(item["type"], "message");
    is_from(item, "output", "terminal", "final_executor");
    assert_eq!(item["content"][0]["text"], "Final workflow output");
}

#[test]
fn test_workflow_output_event_with_list_data() {
    let messages = vec![Message::user("Hello"), Message::assistant("World")];
    let events = events_of(&output("complete", messages));
    assert_eq!(types(&events), ["response.output_item.added"]);
    assert_eq!(events[0]["item"]["content"][0]["text"], "Hello\nWorld");
}

#[test]
fn test_workflow_intermediate_event_with_agent_response_update_dispatched() {
    let update = agent_update(None, vec![Content::text("intermediate progress")]);
    let events = events_of(&intermediate("non_designated", update));
    let added = of_type(&events, "response.output_item.added");
    is_from(
        &added[0]["item"],
        "intermediate",
        "intermediate",
        "non_designated",
    );
    assert_eq!(only_text(&events), "intermediate progress");
    let text = of_type(&events, "response.output_text.delta")[0];
    is_from(text, "intermediate", "intermediate", "non_designated");
}

#[test]
fn test_workflow_intermediate_event_with_string_payload_renders_visible_text() {
    let events = events_of(&intermediate("planner", "plan: starting work".to_owned()));
    assert_eq!(types(&events), ["response.output_item.added"]);
    let item = &events[0]["item"];
    assert_eq!(item["type"], "message");
    is_from(item, "intermediate", "intermediate", "planner");
    assert_eq!(item["content"][0]["text"], "plan: starting work");
}

#[test]
fn test_workflow_intermediate_event_with_message_payload_renders_visible_text() {
    let events = events_of(&intermediate(
        "researcher",
        Message::assistant("research note"),
    ));
    assert_eq!(types(&events), ["response.output_item.added"]);
    let item = &events[0]["item"];
    is_from(item, "intermediate", "intermediate", "researcher");
    assert_eq!(item["content"][0]["text"], "research note");
}

fn details(kind: &str, message: &str) -> ErrorDetails {
    ErrorDetails {
        error_type: kind.to_owned(),
        message: message.to_owned(),
        traceback: None,
        executor_id: Some("failing_executor".to_owned()),
        extra: None,
    }
}

/// The text of the error of the only event.
fn failure(details: ErrorDetails) -> String {
    let events = events_of(&WorkflowEvent::Failed { details });
    assert_eq!(types(&events), ["response.failed"]);
    let response = &events[0]["response"];
    assert_eq!(response["status"], "failed");
    response["error"]["message"].as_str().unwrap().to_owned()
}

#[test]
fn test_workflow_failed_event() {
    let text = "Workflow failed due to test error";
    assert_eq!(failure(details("TestError", text)), text);
}

#[test]
fn test_workflow_failed_event_with_extra() {
    let mut details = details("ValidationError", "Input validation failed");
    let extra = json!({ "field": "email", "reason": "invalid format" });
    details.extra = Some(JsonMap::clone(extra.as_object().unwrap()));
    let text = failure(details);
    for part in ["Input validation failed", "extra:", "email"] {
        assert!(text.contains(part), "{text}");
    }
}

#[test]
fn test_workflow_failed_event_with_traceback() {
    let mut details = details("ValueError", "Invalid input provided");
    details.traceback = Some("the first cause\ncaused by: the second one".to_owned());
    assert_eq!(failure(details), "Invalid input provided");
}

#[test]
fn test_workflow_warning_event() {
    let events = events_of(&WorkflowEvent::Warning {
        message: "This is a warning message".to_owned(),
        origin: EventOrigin::Executor,
    });
    assert_eq!(types(&events), ["response.trace.completed"]);
    assert_eq!(events[0]["data"]["event_type"], "warning");
}

#[test]
fn test_request_info_event() {
    let data = json!({ "action": "approve", "details": "Please approve this action" });
    let events = events_of(&WorkflowEvent::Request(RequestInfo {
        request_id: "req_123".to_owned(),
        source_executor_id: "approval_executor".to_owned(),
        data: DataValue::json(data.clone()),
        response_type: String::data_type(),
    }));
    assert_eq!(types(&events), ["response.request_info.requested"]);
    assert_eq!(events[0]["request_id"], "req_123");
    assert_eq!(events[0]["source_executor_id"], "approval_executor");
    assert_eq!(events[0]["request_data"], data);
    assert_eq!(events[0]["response_schema"], json!({ "type": "string" }));
}

/// The number of the round goes to the list of the events of the screen.
fn is_round(event: &WorkflowEvent, name: &str) {
    let events = events_of(event);
    assert_eq!(types(&events), ["response.workflow_event.completed"]);
    assert_eq!(events[0]["data"]["event_type"], name);
}

#[test]
fn test_superstep_started_event() {
    is_round(
        &WorkflowEvent::SuperstepStarted { iteration: 1 },
        "superstep_started",
    );
}

#[test]
fn test_superstep_completed_event() {
    is_round(
        &WorkflowEvent::SuperstepCompleted { iteration: 1 },
        "superstep_completed",
    );
}
