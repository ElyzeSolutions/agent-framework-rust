//! Which outputs of a workflow are contents for the screen.

use agent_framework_ag_ui::{WorkflowWriter, workflow_contents};
use agent_framework_core::types::{Content, Message};
use agent_framework_workflows::{DataValue, WorkflowEvent};

use crate::support::workflow::{deltas, go, response, say, update, yields};
use crate::support::*;

fn read(output: &DataValue) -> Option<Value> {
    workflow_contents(output).map(as_json)
}

/// The contents come out as they are.
fn passes(contents: &Value, role: Option<&str>) {
    let output = update(contents, role);
    let expected: Vec<Content> = items(contents).map(content).collect();
    assert_eq!(workflow_contents(&output), Some(expected));
}

fn search() -> Value {
    call("search", "call-1", json!({"query": "weather"}))
}

#[tokio::test]
async fn test_workflow_run_non_chat_output_maps_to_custom_output_event() {
    let events = go(&yields(vec![DataValue::json(json!({"count": 3}))])).await;
    let outputs = custom(&events, "workflow_output");
    assert_eq!(each(&outputs, "value"), json!([{"count": 3}]));
}

mod test_latest_assistant_contents {
    use super::*;

    #[test]
    fn test_no_assistant_messages() {
        let answer = response(&json!([{"role": "user", "contents": said("hi")}]));
        assert_eq!(read(&answer), None);
    }

    #[test]
    fn test_assistant_with_empty_contents() {
        let answer = response(&json!([{"role": "assistant", "contents": []}]));
        assert_eq!(read(&answer), None);
    }
}

/// Only a text can make the next output a repeat.
mod test_text_from_contents {
    use super::*;

    fn is_shown_two_times(output: &DataValue) -> bool {
        let mut writer = WorkflowWriter::new("run", "thread");
        let event = WorkflowEvent::Output {
            executor_id: "start".into(),
            data: output.clone(),
        };
        writer.write(&event);
        !writer.write(&event).is_empty()
    }

    #[test]
    fn test_empty_text_skipped() {
        let events = items(&json!([])).count();
        assert_eq!(events, 0);
        let empty = update(&said(""), None);
        let after = [empty, say("Hello")];
        let mut writer = WorkflowWriter::new("run", "thread");
        let events = after.map(|data| {
            let executor_id = "start".into();
            as_json(writer.write(&WorkflowEvent::Output { executor_id, data }))
        });
        assert_eq!(deltas(&chain(&events)), json!(["Hello"]));
    }

    #[test]
    fn test_non_text_content_skipped() {
        let result = json!([function_result("c1", "done")]);
        assert!(is_shown_two_times(&update(&result, Some("tool"))));
        assert!(!is_shown_two_times(&say("Hello")));
    }
}

mod test_workflow_payload_to_contents {
    use super::*;

    #[test]
    fn test_none_payload() {
        assert_eq!(read(&DataValue::json(Value::Null)), None);
    }

    #[test]
    fn test_non_assistant_message() {
        let message = message(&json!({"role": "user", "contents": said("hi")}));
        assert_eq!(read(&DataValue::new::<Message>(message)), None);
    }

    #[test]
    fn test_agent_response_update_non_assistant() {
        assert_eq!(read(&update(&said("hi"), Some("user"))), None);
    }

    #[test]
    fn test_agent_response_update_none_role() {
        passes(&said("hi"), None);
    }

    #[test]
    fn test_agent_response_update_function_call_without_role() {
        passes(&json!([search()]), None);
    }

    #[test]
    fn test_agent_response_update_function_result_with_tool_role() {
        let result = function_result("call-1", json!({"temperature": 72}));
        passes(&json!([result]), Some("tool"));
    }

    #[test]
    fn test_agent_response_update_approval_request_without_role() {
        let question = json!({
            "type": "function_approval_request",
            "id": "approval-1",
            "function_call": search(),
        });
        assert_eq!(read(&update(&json!([question]), None)), None);
    }

    #[test]
    fn test_agent_response_update_mcp_tool_call_without_role() {
        let call = json!({
            "type": "mcp_server_tool_call",
            "call_id": "mcp-1",
            "tool_name": "search",
            "arguments": {"q": "weather"},
        });
        passes(&json!([call]), None);
    }

    #[test]
    fn test_agent_response_update_mcp_tool_result_without_role() {
        passes(
            &json!([mcp_result("mcp-1", json!({"temperature": 72}))]),
            None,
        );
    }

    #[test]
    fn test_agent_response_update_mixed_content_without_role() {
        passes(&json!([said("calling the tool")[0], search()]), None);
    }

    #[test]
    fn test_agent_response_update_explicit_non_assistant_role_drops_text() {
        let both = json!([said("calling the tool")[0], search()]);
        let contents = workflow_contents(&update(&both, Some("tool")));
        assert_eq!(contents, Some(vec![content(&search())]));
    }

    #[test]
    fn test_agent_response_update_assistant_text() {
        passes(&said("hi"), Some("assistant"));
    }

    #[test]
    fn test_list_with_none_item() {
        let list = [
            DataValue::new(Content::text("hi")),
            DataValue::json(Value::Null),
        ];
        assert_eq!(read(&DataValue::list(list.into())), None);
    }

    #[test]
    fn test_empty_list() {
        assert_eq!(read(&DataValue::json(json!([]))), None);
    }

    #[test]
    fn test_string_payload() {
        let contents = workflow_contents(&say("hello"));
        assert_eq!(contents, Some(vec![Content::text("hello")]));
    }

    #[test]
    fn test_content_payload() {
        let text = Content::text("test");
        let contents = workflow_contents(&DataValue::new(text.clone()));
        assert_eq!(contents, Some(vec![text]));
    }

    #[test]
    fn test_unknown_type_returns_none() {
        assert_eq!(read(&DataValue::json(json!(42))), None);
    }
}
