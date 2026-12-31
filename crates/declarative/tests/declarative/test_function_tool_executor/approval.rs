mod test_tool_approval_types {
    use agent_framework_core::types::JsonMap;
    use agent_framework_declarative::{ToolApprovalRequest, ToolApprovalResponse};
    use serde_json::{from_value, json};

    #[test]
    fn test_approval_request() {
        let json = json!({
            "request_id": "test-123",
            "function_name": "dangerous_operation",
            "arguments": {"target": "production"},
        });
        let request: ToolApprovalRequest = from_value(json).unwrap();
        assert_eq!(request.request_id, "test-123");
        assert_eq!(request.function_name, "dangerous_operation");
        let target = ("target".to_owned(), json!("production"));
        assert_eq!(request.arguments, JsonMap::from_iter([target]));
    }

    #[test]
    fn test_approval_response_approved() {
        let response: ToolApprovalResponse = from_value(json!({"approved": true})).unwrap();
        assert_eq!(response, ToolApprovalResponse::approve());
        assert_eq!(response.reason, None);
    }

    #[test]
    fn test_approval_response_rejected() {
        let response = ToolApprovalResponse::reject().because("Not authorized");
        assert!(!response.approved);
        assert_eq!(response.reason.as_deref(), Some("Not authorized"));
    }

    #[test]
    fn test_approval_response_rejects_non_boolean() {
        for approved in [
            json!("true"),
            json!("false"),
            json!(1),
            json!(0),
            json!(null),
        ] {
            let response = from_value::<ToolApprovalResponse>(json!({"approved": approved}));
            assert!(response.is_err(), "{approved}");
        }
    }

    #[test]
    fn test_approval_response_requires_approved() {
        assert!(from_value::<ToolApprovalResponse>(json!({"reason": "yes"})).is_err());
    }
}

mod test_approval_flow {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::Tool;
    use agent_framework_declarative::{ToolApprovalRequest, ToolApprovalResponse, WorkflowFactory};
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, Ran, after};
    use crate::support::tools::{echo, gives_value};

    fn flow(tool: Tool, approval: Option<bool>, output: &Value) -> Flow {
        let mut action = json!({
            "kind": "InvokeFunctionTool",
            "functionName": "my_tool",
            "arguments": {"x": 5},
            "output": output,
        });
        if let Some(approval) = approval {
            action["requireApproval"] = approval.into();
        }
        let actions = after(json!({"Local.send": false}), json!([action]));
        let factory = WorkflowFactory::new().tool("my_tool", tool);
        Flow::with(factory, json!({"actions": actions}))
    }

    fn asks() -> (Flow, Arc<Mutex<Vec<Value>>>) {
        let (tool, calls) = echo("my_tool");
        (
            flow(tool, Some(true), &json!({"result": "Local.result"})),
            calls,
        )
    }

    fn question(ran: &Ran) -> ToolApprovalRequest {
        ran.requests().remove(0)
    }

    fn answer(approved: bool) -> ToolApprovalResponse {
        if approved {
            ToolApprovalResponse::approve()
        } else {
            ToolApprovalResponse::reject()
        }
    }

    #[tokio::test]
    async fn test_auto_send_on_approval_resume() {
        for approved in [true, false] {
            for send in [true, false] {
                // The value is read when the tool runs, and not when the question goes out.
                let tool = gives_value("my_tool", |_| json!("hello"));
                let (approval, shown) = (Some(true), format!("={send}"));
                let output = json!({"result": "Local.result", "messages": "Local.messages", "autoSend": shown});
                let flow = flow(tool, approval, &output);
                let ran = flow.run(json!({})).await;
                assert_eq!(ran.outputs(), [""; 0]);
                let ran = flow
                    .answer(&question(&ran).request_id, answer(approved))
                    .await;
                if approved {
                    assert_eq!(ran.get("Local.result"), "hello");
                } else {
                    assert_eq!(ran.get("Local.result.rejected"), true);
                }
                let messages = ran.get("Local.messages").as_array().unwrap();
                assert_eq!(messages.len(), if approved { 2 } else { 1 });
                assert_eq!(ran.outputs(), vec!["hello"; usize::from(approved && send)]);
            }
        }
    }

    #[tokio::test]
    async fn test_auto_send_error_after_approval_request() {
        for approved in [false, true] {
            let (tool, calls) = echo("my_tool");
            let output = json!({
                "result": "Local.result",
                "messages": "Local.messages",
                "autoSend": "=1 / 0 > 0",
            });
            let flow = flow(tool, Some(true), &output);
            let id = question(&flow.run(json!({})).await).request_id;
            let answer = answer(approved).because("Declined");
            let ran = flow.try_answer(&id, answer).await;
            assert_eq!(calls.lock().unwrap().len(), 0);
            if approved {
                assert!(ran.is_err());
                continue;
            }
            let ran = ran.unwrap();
            let expected = json!({"approved": false, "rejected": true, "reason": "Declined"});
            assert_eq!(ran.get("Local.result"), &expected);
            let expected = "Function 'my_tool' was rejected: Declined";
            assert_eq!(ran.get("Local.messages")[0]["text"], expected);
            assert_eq!(ran.outputs(), [""; 0]);
        }
    }

    #[tokio::test]
    async fn test_approval_required_emits_request() {
        let (flow, calls) = asks();
        let question = question(&flow.run(json!({})).await);
        assert_eq!(question.function_name, "my_tool");
        assert_eq!(Value::from(question.arguments), json!({"x": 5}));
        assert_eq!(calls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_approval_response_approved() {
        let (flow, calls) = asks();
        let id = question(&flow.run(json!({})).await).request_id;
        let ran = flow.answer(&id, answer(true)).await;
        assert_eq!(*calls.lock().unwrap(), [json!({"x": 5})]);
        assert_eq!(ran.get("Local.result"), &json!({"x": 5}));
    }

    #[tokio::test]
    async fn test_approval_response_rejected() {
        let (flow, calls) = asks();
        let id = question(&flow.run(json!({})).await).request_id;
        let ran = flow
            .answer(&id, answer(false).because("Not authorized"))
            .await;
        let expected = json!({"approved": false, "rejected": true, "reason": "Not authorized"});
        assert_eq!(ran.get("Local.result"), &expected);
        assert_eq!(calls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_registered_tool_approval_is_honored() {
        for approval in [None, Some(false), Some(true)] {
            for approved in [true, false] {
                let (tool, calls) = echo("my_tool");
                let flow = flow(tool.needs_approval(), approval, &json!({}));
                let question = question(&flow.run(json!({})).await);
                assert_eq!(calls.lock().unwrap().len(), 0);
                flow.answer(&question.request_id, answer(approved)).await;
                assert_eq!(calls.lock().unwrap().len(), usize::from(approved));
            }
        }
    }

    #[tokio::test]
    async fn test_unmarked_tool_uses_action_approval() {
        for approval in [None, Some(false), Some(true)] {
            let (tool, calls) = echo("my_tool");
            let ran = flow(tool, approval, &json!({})).run(json!({})).await;
            let asks = approval == Some(true);
            assert_eq!(
                ran.requests::<ToolApprovalRequest>().len(),
                usize::from(asks)
            );
            assert_eq!(calls.lock().unwrap().len(), usize::from(!asks));
        }
    }
}
