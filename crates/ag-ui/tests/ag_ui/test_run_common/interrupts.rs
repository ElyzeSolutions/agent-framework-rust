use agent_framework_ag_ui::{
    Event, RunInput, find_resume, read_answers, read_answers_strictly, run_finished,
};

use super::super::logs::logs_of;
use super::super::support::*;

/// `_normalize_resume_interrupts`
fn answers(resume: &Value) -> Value {
    as_json(read_answers(resume))
}

/// `_extract_resume_payload`
fn resume_of(input: &Value) -> Value {
    let props = input
        .get("forwarded_props")
        .or_else(|| input.get("forwardedProps"));
    find_resume(input.get("resume"), props).unwrap_or_default()
}

fn finished(run_id: &str, thread_id: &str, interrupts: &Value) -> Event {
    run_finished(run_id, thread_id, &objects(interrupts))
}

fn request(input: &Value) -> RunInput {
    serde_json::from_value(input.clone()).unwrap()
}

mod test_normalize_resume_interrupts {
    use super::*;

    #[test]
    fn test_plain_list_of_dicts() {
        let result = answers(&json!([{"id": "x", "value": "y"}]));
        assert_eq!(result, json!([{"id": "x", "value": "y"}]));
    }

    #[test]
    fn test_dict_with_singular_interrupt_key() {
        let result = answers(&json!({"interrupt": [{"id": "x", "value": "y"}]}));
        assert_eq!(result, json!([{"id": "x", "value": "y"}]));
    }

    #[test]
    fn test_dict_without_interrupts_key_wraps_as_candidate() {
        let result = answers(&json!({"id": "x", "value": "y"}));
        assert_eq!(result, json!([{"id": "x", "value": "y"}]));
    }

    #[test]
    fn test_non_dict_items_in_list_are_skipped() {
        let result = answers(&json!([null, "string", {"id": "x", "value": "y"}]));
        assert_eq!(result, json!([{"id": "x", "value": "y"}]));
    }

    #[test]
    fn test_items_missing_id_are_skipped() {
        let result = answers(&json!([{"name": "test"}]));
        assert_eq!(result, json!([]));
    }

    #[test]
    fn test_response_key_used_as_value() {
        let result = answers(&json!([{"id": "x", "response": "approved"}]));
        assert_eq!(result, json!([{"id": "x", "value": "approved"}]));
    }

    #[test]
    fn test_neither_value_nor_response_uses_remaining_fields() {
        let result = answers(&json!([{"id": "x", "extra": "data", "more": 42}]));
        assert_eq!(
            result,
            json!([{"id": "x", "value": {"extra": "data", "more": 42}}])
        );
    }

    #[test]
    fn test_none_payload_returns_empty() {
        assert_eq!(answers(&Value::Null), json!([]));
    }

    #[test]
    fn test_non_dict_non_list_returns_empty() {
        assert_eq!(answers(&json!(42)), json!([]));
    }

    #[test]
    fn test_interrupt_id_key_used_as_id() {
        let result = answers(&json!([{"interruptId": "abc", "value": "yes"}]));
        assert_eq!(result, json!([{"id": "abc", "value": "yes"}]));
    }

    #[test]
    fn test_tool_call_id_key_used_as_id() {
        let result = answers(&json!([{"toolCallId": "tc1", "value": "done"}]));
        assert_eq!(result, json!([{"id": "tc1", "value": "done"}]));
    }

    #[test]
    fn test_canonical_resume_entry_uses_interrupt_id_and_payload() {
        let result = answers(
            &json!([{"interrupt_id": "req_1", "status": "resolved", "payload": {"approved": true}}]),
        );
        assert_eq!(
            result,
            json!([{"id": "req_1", "value": {"approved": true}, "status": "resolved"}])
        );
    }
}

mod test_strict_resume_entries {
    use super::*;

    #[test]
    fn test_tool_call_id_key_used_as_interrupt_id() {
        let entries = as_json(
            read_answers_strictly(&json!([{"toolCallId": "call_1", "approved": true}])).unwrap(),
        );
        assert_eq!(
            entries,
            json!([{"interrupt_id": "call_1", "status": "resolved", "payload": {"approved": true}}])
        );
    }
}

mod test_extract_resume_payload {
    use super::*;

    #[test]
    fn test_forwarded_props_resume_not_nested_in_command() {
        let result = resume_of(&json!({"forwarded_props": {"resume": "data"}}));
        assert_eq!(result, "data");
    }

    #[test]
    fn test_forwarded_props_not_dict_returns_none() {
        let result = resume_of(&json!({"forwarded_props": "string"}));
        assert!(result.is_null());
    }

    #[test]
    fn test_resume_key_has_priority() {
        let result = resume_of(&json!({"resume": "direct", "forwarded_props": {"resume": "fp"}}));
        assert_eq!(result, "direct");
    }

    #[test]
    fn test_no_resume_at_all() {
        let result = resume_of(&json!({"messages": []}));
        assert!(result.is_null());
    }

    #[test]
    fn test_forwarded_props_camelcase() {
        let result = resume_of(&json!({"forwardedProps": {"resume": "camel"}}));
        assert_eq!(result, "camel");
    }
}

mod test_run_finished_event {
    use super::*;

    #[test]
    fn test_build_run_finished_event_with_interrupt_outcome() {
        let event = finished(
            "run-1",
            "thread-1",
            &json!([{"id": "req_1", "value": {"x": 1}}]),
        );
        let dumped = as_json(event);
        assert_eq!(dumped["runId"], "run-1");
        assert_eq!(dumped["threadId"], "thread-1");
        assert!(!has(&dumped, "interrupt"));
        assert_eq!(
            dumped["outcome"],
            json!({
                "type": "interrupt",
                "interrupts": [{
                    "id": "req_1",
                    "reason": "input_required",
                    "metadata": {"agent_framework": {"value": {"x": 1}}},
                }],
            })
        );
    }

    #[test]
    fn test_build_run_finished_event_logs_when_interrupts_all_drop() {
        let (event, logs) = logs_of(|| {
            finished(
                "run-1",
                "thread-1",
                &json!([{"reason": "input_required", "message": "Need input"}]),
            )
        });
        let dumped = as_json(event);
        assert!(!has(&dumped, "outcome"));
        assert!(has(
            logs.join(
                "
"
            ),
            "1 interrupt(s) present but none carried an id/interruptId"
        ));
    }
}

#[test]
fn test_snapshot_hydration_classification_is_shared() {
    for (input_data, snapshot_enabled, supports_checkpoint_resume, expected) in [
        (json!({"messages": []}), true, false, true),
        (json!({"messages": []}), true, true, true),
        (
            json!({"messages": [{"role": "user", "content": "continue"}]}),
            true,
            false,
            false,
        ),
        (
            json!({"messages": [], "resume": [{"interruptId": "i1"}]}),
            true,
            false,
            false,
        ),
        (
            json!({"messages": [], "forwardedProps": {"resume": [{"interruptId": "i1"}]}}),
            true,
            false,
            false,
        ),
        (
            json!({"messages": [], "forwardedProps": {"command": {"resume": [{"interruptId": "i1"}]}}}),
            true,
            false,
            false,
        ),
        (
            json!({"messages": [], "forwardedProps": {"checkpoint_id": "cp1"}}),
            true,
            false,
            true,
        ),
        (
            json!({"messages": [], "forwardedProps": {"checkpoint_id": "cp1"}}),
            true,
            true,
            false,
        ),
        (json!({"messages": []}), false, false, false),
    ] {
        assert_eq!(
            snapshot_enabled && request(&input_data).is_replay(supports_checkpoint_resume),
            expected,
            "{input_data}"
        );
    }
}
