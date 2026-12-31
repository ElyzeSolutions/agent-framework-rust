//! The JSON of a client becomes the type that the workflow waits for.

use std::collections::BTreeMap;

use agent_framework_ag_ui::{AgUiWorkflow, workflow_response};
use agent_framework_core::types::{Content, Message};
use agent_framework_workflows::{
    DataType, DataValue, RequestInfo, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};

use crate::support::workflow::{
    Open, alone, approval, asks, go, resumes, run, run_unnamed, say, starts,
};
use crate::support::*;

fn request(question: DataValue, answer: DataType) -> RequestInfo {
    RequestInfo {
        request_id: "a1".to_owned(),
        source_executor_id: "somebody".to_owned(),
        data: question,
        response_type: answer,
    }
}

/// Reads an answer when nobody but the type decides.
fn read(answer: &Value, wanted: &DataType) -> Option<DataValue> {
    let workflow = alone(starts("start", |_| async { Ok(()) }));
    workflow_response(&workflow, &request(say("?"), wanted.clone()), answer)
}

fn read_as<T: WorkflowData>(answer: &Value) -> Option<T> {
    read(answer, &T::data_type())?.get()
}

fn read_json(answer: &Value, wanted: &DataType) -> Option<Value> {
    Some(read(answer, wanted)?.to_json().unwrap())
}

/// A workflow that waits for an answer of the type `A`.
fn waits_for<A: WorkflowData>() -> Workflow {
    let executor = starts("somebody", |_| async { Ok(()) });
    let executor = executor.on_answer(|_: String, _: A, _: Open| async { Ok(()) });
    let executor = executor.build().unwrap();
    WorkflowBuilder::new(&executor).build().unwrap()
}

/// Reads an answer for an executor that needs the type `A` of the program.
fn read_own<A: WorkflowData>(answer: &Value) -> Option<A> {
    let request = request(say("?"), A::data_type());
    workflow_response(&waits_for::<A>(), &request, answer)?.get()
}

macro_rules! data {
    ($name:ident, $text:literal) => {
        impl WorkflowData for $name {
            fn data_type() -> DataType {
                DataType::named($text)
            }
        }
    };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PlanReview {
    review: Vec<Message>,
}
data!(PlanReview, "plan_review");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Tagged {
    note: Message,
    revision: Option<Message>,
    metadata: BTreeMap<String, String>,
}
data!(Tagged, "tagged");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mystery {
    value: Value,
}
data!(Mystery, "mystery");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Decision {
    approved: bool,
}
data!(Decision, "decision");

#[test]
fn test_coerce_message_accepts_string_payload() {
    let message: Message = read_as(&json!("Please continue")).unwrap();
    assert_eq!(message.role, "user");
    assert_eq!(message.contents, [Content::text("Please continue")]);
}

#[test]
fn test_coerce_message_accepts_content_key_variant() {
    let answer = json!({"role": "assistant", "content": {"type": "text", "content": "Done"}});
    let message: Message = read_as(&answer).unwrap();
    assert_eq!(message.role, "assistant");
    assert_eq!(message.contents, [Content::text("Done")]);
}

#[test]
fn test_coerce_response_for_request_bool_int_float_and_mismatch() {
    assert_eq!(read_as::<bool>(&json!(true)), Some(true));
    assert_eq!(read_as::<bool>(&json!("true")), Some(true));
    assert_eq!(read_as::<bool>(&json!(1)), None);

    assert_eq!(read_as::<i64>(&json!(7)), Some(7));
    assert_eq!(read_as::<i64>(&json!("7")), Some(7));
    assert_eq!(read_as::<i64>(&json!(true)), None);

    assert_eq!(read_as::<f64>(&json!(2)), Some(2.0));
    assert_eq!(read_as::<f64>(&json!("2.5")), Some(2.5));
    assert_eq!(read_as::<f64>(&json!(true)), None);

    let map = <BTreeMap<String, Value>>::data_type();
    assert!(read(&json!("[1,2,3]"), &map).is_none());
}

#[test]
fn test_coerce_response_for_request_builds_dataclass_from_json() {
    let texts = |answer: Value| {
        let review = read_own::<PlanReview>(&answer)?.review;
        Some(review.iter().map(Message::text).collect::<Vec<_>>())
    };
    assert_eq!(texts(json!({"review": []})), Some(Vec::new()));
    let expected = Some(vec!["add tests".to_owned()]);
    let as_text = json!(r#"{"review": [{"role": "user", "content": "add tests"}]}"#);
    assert_eq!(texts(as_text), expected);
    assert_eq!(texts(json!({"review": ["add tests"]})), expected);
    assert_eq!(texts(json!({"unknown": 1})), None);
    assert_eq!(texts(json!("approve")), None);
}

#[test]
fn test_coerce_response_for_request_leaves_non_message_fields_untouched() {
    let raw = json!({"role": "admin", "content": "keep raw"});
    let answer = json!({
        "note": {"role": "user", "content": "translate me"},
        "revision": {"role": "user", "content": "optional fields too"},
        "metadata": raw,
    });
    let tagged: Tagged = read_own(&answer).unwrap();
    assert_eq!(tagged.note.text(), "translate me");
    assert_eq!(tagged.revision.unwrap().text(), "optional fields too");
    assert_eq!(json!(tagged.metadata), raw);
}

#[test]
fn test_coerce_response_for_request_rejects_malformed_message_field_payloads() {
    assert!(read_own::<PlanReview>(&json!({"review": "not-a-list"})).is_none());
    assert!(read_own::<PlanReview>(&json!({"review": [42]})).is_none());
}

#[test]
fn test_coerce_response_for_request_skips_normalization_without_resolvable_hints() {
    let mystery: Mystery = read_own(&json!({"value": 1})).unwrap();
    assert_eq!(mystery.value, 1);
}

#[test]
fn test_coerce_response_for_request_builds_pydantic_model_from_json() {
    assert!(
        read_own::<Decision>(&json!({"approved": true}))
            .unwrap()
            .approved
    );
    assert!(read_own::<Decision>(&json!({"approved": "not-a-bool"})).is_none());
}

mod test_coerce_json_value {
    use super::*;

    fn unchanged(answer: &Value) {
        assert_eq!(read_json(answer, &DataType::Any).as_ref(), Some(answer));
    }

    #[test]
    fn test_empty_string() {
        unchanged(&json!(""));
    }

    #[test]
    fn test_whitespace_string() {
        unchanged(&json!("   "));
    }

    #[test]
    fn test_valid_json_parsed() {
        let read = read_json(&json!(r#"{"a": 1}"#), &DataType::Any);
        assert_eq!(read, Some(json!({"a": 1})));
    }

    #[test]
    fn test_invalid_json_returned_as_is() {
        unchanged(&json!("not json"));
    }

    #[test]
    fn test_non_string_returned_as_is() {
        unchanged(&json!(42));
        unchanged(&Value::Null);
    }
}

mod test_coerce_content {
    use super::*;

    #[test]
    fn test_non_dict_returns_none() {
        assert_eq!(read_as::<Content>(&json!([1, 2, 3])), None);
        assert_eq!(read_as::<Content>(&json!(42)), None);
    }

    /// The call in the decision has no type, so nobody can read it.
    #[test]
    fn test_auto_function_approval_response_type_attempted() {
        let answer = json!({
            "approved": true,
            "id": "a1",
            "function_call": {"call_id": "c1", "name": "fn", "arguments": "{}"},
        });
        let question = DataValue::new(approval("a1", "fn", "c1", &json!({})));
        let request = request(question, Content::data_type());
        let workflow = waits_for::<Content>();
        assert!(workflow_response(&workflow, &request, &answer).is_none());
    }

    #[test]
    fn test_valid_text_content_dict() {
        let content = read_as::<Content>(&json!({"type": "text", "text": "hello"}));
        assert_eq!(content, Some(Content::text("hello")));
    }
}

mod test_coerce_message_content {
    use super::*;

    #[test]
    fn test_string_content() {
        let message: Message = read_as(&json!({"role": "user", "contents": ["hello"]})).unwrap();
        assert_eq!(message.contents, [Content::text("hello")]);
    }

    #[test]
    fn test_none_input_returns_none() {
        let answer = json!({"role": "user", "contents": [null]});
        assert!(read_as::<Message>(&answer).is_none());
    }
}

mod test_coerce_message {
    use super::*;

    #[test]
    fn test_non_dict_non_str_returns_none() {
        assert!(read_as::<Message>(&json!(123)).is_none());
    }

    #[test]
    fn test_empty_contents() {
        let message: Message = read_as(&json!({"role": "user"})).unwrap();
        assert_eq!(message.contents, [Content::text("")]);
    }

    #[test]
    fn test_dict_with_content_key_variant() {
        let answer = json!({"role": "assistant", "content": "Done"});
        let message: Message = read_as(&answer).unwrap();
        assert_eq!(message.role, "assistant");
        assert_eq!(message.contents.len(), 1);
    }
}

mod test_coerce_response_for_request {
    use super::*;

    #[test]
    fn test_response_type_any() {
        let read = read_json(&json!({"a": 1}), &DataType::Any);
        assert_eq!(read, Some(json!({"a": 1})));
    }

    #[test]
    fn test_list_coercion_bare_list() {
        let read = read_json(&json!([1, 2]), &<Vec<DataValue>>::data_type());
        assert_eq!(read, Some(json!([1, 2])));
    }

    #[test]
    fn test_list_content_coercion() {
        let contents: Vec<Content> = read_as(&said("hi")).unwrap();
        assert_eq!(contents, [Content::text("hi")]);
    }

    #[test]
    fn test_list_message_coercion() {
        let answer = json!([{"role": "user", "contents": said("hi")}]);
        let messages: Vec<Message> = read_as(&answer).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text(), "hi");
    }

    #[test]
    fn test_list_coercion_fails_returns_none() {
        assert!(read_as::<Vec<Content>>(&json!([null])).is_none());
    }

    #[test]
    fn test_str_coercion_from_dict() {
        let text: String = read_as(&json!({"a": 1})).unwrap();
        assert!(text.contains("\"a\""));
    }

    #[test]
    fn test_unknown_type_mismatch() {
        assert!(read_own::<Decision>(&json!("not_custom")).is_none());
    }
}

mod test_coerce_responses_for_pending_requests_strict {
    use super::*;

    #[tokio::test]
    async fn test_event_request_id_alias_is_validated() {
        let workflow: AgUiWorkflow = asks("canonical-request", say("?"), bool::data_type());
        go(&workflow).await;
        let answer = resumes("canonical-request", &json!("not-a-bool"));
        let events = run(&workflow, &answer).await;
        exactly(&events, &["RUN_STARTED", "RUN_ERROR"]);
        assert_eq!(events[1]["code"], "WORKFLOW_RESUME_INVALID_RESPONSE");
    }
}

/// A new thread has no questions. So an answer in the messages is refused, and all others start the workflow.
mod test_extract_responses_from_messages {
    use super::*;

    async fn is_answer(messages: Value) -> bool {
        let workflow =
            AgUiWorkflow::per_thread(|_| Ok(alone(starts("start", |_| async { Ok(()) }))));
        let events = run_unnamed(&workflow, &json!({"messages": messages})).await;
        let refused = of_type(&events, "RUN_ERROR");
        if refused == json!([]) {
            bookends(&events);
            return false;
        }
        assert_eq!(refused[0]["code"], "WORKFLOW_RESUME_NOT_FOUND");
        true
    }

    fn result(call_id: &str) -> Value {
        json!({"role": "tool", "toolCallId": call_id, "content": "ok"})
    }

    fn decided(is_yes: bool) -> Value {
        json!({"role": "user", "content": "", "function_approvals": [{
            "approved": is_yes,
            "id": "approval-1",
            "call_id": "call-1",
            "name": "do_action",
            "arguments": {"x": 1},
        }]})
    }

    #[tokio::test]
    async fn test_function_result_extracted() {
        assert!(is_answer(json!([result("call-1")])).await);
    }

    #[tokio::test]
    async fn test_function_result_without_call_id_skipped() {
        assert!(!is_answer(json!([result("")])).await);
    }

    #[tokio::test]
    async fn test_function_approval_response_extracted() {
        assert!(is_answer(json!([decided(true)])).await);
    }

    #[tokio::test]
    async fn test_denied_approval_response_extracted() {
        assert!(is_answer(json!([decided(false)])).await);
    }

    #[tokio::test]
    async fn test_mixed_result_and_approval() {
        assert!(is_answer(json!([result("call-1"), decided(true)])).await);
    }

    #[tokio::test]
    async fn test_text_content_skipped() {
        assert!(!is_answer(json!([{"role": "user", "content": "hello"}])).await);
    }

    #[tokio::test]
    async fn test_empty_messages() {
        assert!(!is_answer(json!([])).await);
    }
}
