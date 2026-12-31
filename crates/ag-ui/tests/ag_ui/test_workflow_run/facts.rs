//! A question for the screen, and what an error tells.

use agent_framework_ag_ui::{WorkflowWriter, workflow_interrupt};
use agent_framework_workflows::{DataType, DataValue, ErrorDetails, RequestInfo, WorkflowEvent};

use crate::support::workflow::{say, written};
use crate::support::*;

fn asked(request_id: &str, data: DataValue) -> RequestInfo {
    RequestInfo {
        request_id: request_id.to_owned(),
        source_executor_id: "asker".to_owned(),
        data,
        response_type: DataType::Any,
    }
}

fn cards(data: Value) -> Value {
    let request = asked("r1", DataValue::json(data));
    let mut writer = WorkflowWriter::new("run", "thread");
    let events = as_json(writer.write(&WorkflowEvent::Request(request)));
    each(&custom(&events, "WorkflowInterruptEvent"), "value")
}

fn failed(error_type: &str, message: &str) -> WorkflowEvent {
    let details = ErrorDetails {
        error_type: error_type.to_owned(),
        message: message.to_owned(),
        traceback: None,
        executor_id: None,
        extra: None,
    };
    WorkflowEvent::Failed { details }
}

mod test_interrupt_entry_for_request_event {
    use super::*;

    #[test]
    fn test_request_id_none() {
        assert_eq!(workflow_interrupt(&asked("", say("text"))), None);
    }

    #[test]
    fn test_dict_data_used_directly() {
        let request = asked("r1", DataValue::json(json!({"key": "val"})));
        let interrupt = json!(workflow_interrupt(&request));
        assert_eq!(interrupt["id"], "r1");
        assert_eq!(interrupt["reason"], "input_required");
        assert_eq!(interrupt["value"], json!({"key": "val"}));
        let facts = &interrupt["metadata"]["agent_framework"];
        assert_eq!(facts["type"], "workflow_request_info");
        assert_eq!(facts["request_id"], "r1");
    }

    #[test]
    fn test_non_dict_data_wrapped() {
        let interrupt = json!(workflow_interrupt(&asked("r1", say("text"))));
        assert_eq!(interrupt["id"], "r1");
        assert_eq!(interrupt["reason"], "input_required");
        assert_eq!(interrupt["value"], json!({"data": "text"}));
        let facts = &interrupt["metadata"]["agent_framework"];
        assert_eq!(facts["value"], json!({"data": "text"}));
    }
}

mod test_request_payload_from_request_event {
    use super::*;

    #[test]
    fn test_falsy_request_id_returns_none() {
        let request = WorkflowEvent::Request(asked("", DataValue::json(Value::Null)));
        exactly(&written(&[request]), &["RUN_STARTED", "RUN_FINISHED"]);
    }
}

mod test_workflow_interrupt_event_value {
    use super::*;

    #[test]
    fn test_none_data() {
        assert_eq!(cards(Value::Null), json!([]));
    }

    #[test]
    fn test_string_data() {
        assert_eq!(cards(json!("text")), json!(["text"]));
    }

    #[test]
    fn test_dict_data_serialized() {
        let card = cards(json!({"key": "val"}))[0].clone();
        assert_eq!(loads(&card), json!({"key": "val"}));
    }
}

mod test_custom_event_value {
    use super::*;

    fn value_of(data: Value) -> Value {
        let event = WorkflowEvent::Custom {
            name: "custom".to_owned(),
            executor_id: "start".into(),
            data: DataValue::json(data),
        };
        custom(&written(&[event]), "custom")[0]["value"].clone()
    }

    #[test]
    fn test_event_with_data() {
        assert_eq!(value_of(json!({"progress": 50})), json!({"progress": 50}));
    }

    #[test]
    fn test_event_with_no_custom_fields() {
        assert_eq!(value_of(Value::Null), Value::Null);
    }
}

mod test_details_message {
    use agent_framework_testkit::Logs;

    use super::*;

    #[test]
    fn test_details_with_message() {
        let logs = Logs::start();
        written(&[failed("TestError", "Custom error")]);
        let lines = logs.lines();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].1.contains("Custom error"));
    }
}

mod test_details_code {
    use super::*;

    fn error_of(error_type: &str) -> Value {
        last(&written(&[failed(error_type, "err")]))
    }

    #[test]
    fn test_details_with_error_type() {
        assert_eq!(error_of("ValueError")["code"], "ValueError");
    }

    #[test]
    fn test_details_with_empty_error_type() {
        let error = error_of("");
        assert_eq!(error["type"], "RUN_ERROR");
        assert!(!has(&error, "code"));
    }
}
