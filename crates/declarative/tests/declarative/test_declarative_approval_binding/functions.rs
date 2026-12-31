mod test_function_tool_approval_binding {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::JsonMap;
    use agent_framework_declarative::{ToolApprovalRequest, ToolApprovalResponse, WorkflowFactory};
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, Ran, after};
    use crate::support::tools::echo;

    /// A workflow that asks before `my_tool` gets `Local.x`, and the calls of the tool.
    fn flow() -> (Flow, Arc<Mutex<Vec<Value>>>) {
        let (tool, calls) = echo("my_tool");
        let action = json!({
            "kind": "InvokeFunctionTool",
            "id": "fn_action",
            "functionName": "my_tool",
            "arguments": {"x": "=Local.x"},
            "requireApproval": true,
            "output": {"result": "Local.result"},
        });
        let actions = after(json!({"Local.x": 1}), json!([action]));
        let factory = WorkflowFactory::new().tool("my_tool", tool);
        let definition = json!({"name": "binding", "actions": actions});
        (Flow::with(factory, definition), calls)
    }

    fn question(ran: &Ran) -> ToolApprovalRequest {
        ran.requests().remove(0)
    }

    #[tokio::test]
    async fn test_request_id_matches_framework_pending_key() {
        let ran = flow().0.run(json!({})).await;
        let id = &ran.result.requests()[0].request_id;
        assert_eq!(&question(&ran).request_id, id);
    }

    #[tokio::test]
    async fn test_resume_uses_request_payload_arguments() {
        let (flow, calls) = flow();
        let question = question(&flow.run(json!({})).await);
        assert_eq!(
            question.arguments,
            JsonMap::from_iter([("x".to_owned(), json!(1))])
        );
        flow.answer(&question.request_id, ToolApprovalResponse::approve())
            .await;
        assert_eq!(*calls.lock().unwrap(), [json!({"x": 1})]);
    }

    #[tokio::test]
    async fn test_truthy_malformed_response_does_not_invoke() {
        for approved in [json!("true"), json!(1), json!(null)] {
            let (flow, calls) = flow();
            let question = question(&flow.run(json!({})).await);
            let answer = json!({"approved": approved, "reason": null});
            let error = flow.try_answer(&question.request_id, answer).await;
            assert!(error.is_err());
            assert_eq!(calls.lock().unwrap().len(), 0);
        }
    }

    #[tokio::test]
    async fn test_concurrent_pending_approvals_do_not_swap() {
        // Two runs wait at the same time. The answers come in the other order.
        let ((one, first), (two, second)) = (flow(), flow());
        let ask_one = question(&one.run(json!({})).await).request_id;
        let ask_two = question(&two.run(json!({})).await).request_id;
        assert_ne!(ask_one, ask_two);
        assert!(
            one.try_answer(&ask_two, ToolApprovalResponse::approve())
                .await
                .is_err()
        );
        two.answer(&ask_two, ToolApprovalResponse::approve()).await;
        assert_eq!(
            (first.lock().unwrap().len(), second.lock().unwrap().len()),
            (0, 1)
        );
        one.answer(&ask_one, ToolApprovalResponse::approve()).await;
        assert_eq!(
            (first.lock().unwrap().len(), second.lock().unwrap().len()),
            (1, 1)
        );
    }

    #[tokio::test]
    async fn test_resume_ignores_stale_state_at_old_approval_key() {
        let (flow, calls) = flow();
        let id = question(&flow.run(json!({})).await).request_id;
        let mut saved = flow.storage.latest("binding").await.unwrap().unwrap();
        let old = json!({"function_name": "other", "arguments": {"x": 999}});
        saved
            .state
            .insert("_tool_approval_state_fn_action".into(), old);
        saved.checkpoint_id = "changed".into();
        flow.storage.save(&saved).await.unwrap();
        let run = flow.workflow.resume().checkpoint("changed");
        let run = run.storage(Arc::<InMemoryCheckpointStorage>::clone(&flow.storage));
        let run = run.answer(&id, ToolApprovalResponse::approve());
        in_time(run.into_future()).await.unwrap();
        assert_eq!(*calls.lock().unwrap(), [json!({"x": 1})]);
    }

    #[tokio::test]
    async fn test_fresh_executor_resume_works() {
        let (first, _) = flow();
        let id = question(&first.run(json!({})).await).request_id;
        let saved = first.storage.latest("binding").await.unwrap().unwrap();
        // A new process has the same definition and the saved state.
        let (second, calls) = flow();
        let run = second.workflow.resume().checkpoint(saved.checkpoint_id);
        let run = run.storage(Arc::<InMemoryCheckpointStorage>::clone(&first.storage));
        let run = run.answer(&id, ToolApprovalResponse::approve());
        assert_eq!(
            in_time(run.into_future()).await.unwrap().requests().len(),
            0
        );
        assert_eq!(*calls.lock().unwrap(), [json!({"x": 1})]);
    }

    #[tokio::test]
    async fn test_rejection_uses_request_payload_function_name() {
        let (flow, calls) = flow();
        let question = question(&flow.run(json!({})).await);
        assert_eq!(question.function_name, "my_tool");
        let answer = ToolApprovalResponse::reject().because("not authorized");
        let ran = flow.answer(&question.request_id, answer).await;
        assert_eq!(ran.get("Local.result.rejected"), true);
        assert_eq!(ran.get("Local.result.reason"), "not authorized");
        assert_eq!(calls.lock().unwrap().len(), 0);
    }
}
