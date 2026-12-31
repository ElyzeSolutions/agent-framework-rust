//! Questions and answers in the options.

use super::*;

async fn sent(extra: &Value) -> Value {
    let transport = server(&in_events(&[]));
    let question = asks(&client(transport.clone())).options(with_extra(extra));
    question.ask(Caller::Client).await.unwrap();
    transport.bodies().remove(0)
}

mod test_agui_chat_client {
    use agent_framework_ag_ui::{Interrupt, ResumeEntry, ResumeStatus};

    use super::*;

    #[tokio::test]
    async fn test_interrupt_options_transmission() {
        let body = sent(&json!({
            "available_interrupts": [{"id": "req_1", "type": "request_info"}],
            "resume": {"interrupts": [{"id": "req_1", "value": "approved"}]},
        }))
        .await;
        assert_eq!(
            body["availableInterrupts"],
            json!([{"id": "req_1", "reason": "input_required"}])
        );
        assert_eq!(
            body["resume"],
            json!([{"interruptId": "req_1", "status": "resolved", "payload": "approved"}])
        );
    }

    #[tokio::test]
    async fn test_typed_interrupt_options_forward_canonical_protocol_shape() {
        let interrupt = Interrupt {
            id: "approval_1".to_owned(),
            reason: "tool_call".to_owned(),
            tool_call_id: Some("call_1".to_owned()),
            response_schema: Some(object(&json!({"type": "object"}))),
            ..Interrupt::default()
        };
        let answer = ResumeEntry {
            interrupt_id: "approval_1".to_owned(),
            status: ResumeStatus::Resolved,
            payload: Some(json!({"approved": true})),
            metadata: None,
        };
        let body = sent(&json!({"available_interrupts": [interrupt], "resume": [answer]})).await;
        assert_eq!(
            body["availableInterrupts"],
            json!([{
                "id": "approval_1",
                "reason": "tool_call",
                "toolCallId": "call_1",
                "responseSchema": {"type": "object"},
            }])
        );
        assert_eq!(
            body["resume"],
            json!([{"interruptId": "approval_1", "status": "resolved", "payload": {"approved": true}}])
        );
    }
}
