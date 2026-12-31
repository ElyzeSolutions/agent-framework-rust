mod test_agent_executors {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::RunValues;
    use serde_json::{Value, json};

    use crate::support::agents::Scripted;
    use crate::support::flow::Flow;

    #[tokio::test]
    async fn test_invoke_agent_not_found() {
        let action = json!({
            "kind": "InvokeAzureAgent",
            "agent": "non_existent_agent",
            "input": "test input",
        });
        let error = Flow::of(json!([action])).try_run(json!({})).await;
        let error = error.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert!(error.to_string().contains("non_existent_agent"), "{error}");
        assert!(
            error.to_string().contains("not found in registry"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn test_invoke_agent_skips_internal_workflow_kwargs() {
        let agent = Scripted::saying("ok");
        let factory = WorkflowFactory::new().shared_agent("StubAgent", agent.shared());
        let action = json!({"kind": "InvokeAzureAgent", "agent": "StubAgent", "input": "hello"});
        let flow = Flow::with(factory, json!({"actions": [action]}));
        let props = json!({"a": 1});
        let values = RunValues::new().with("forwarded_props", props.clone());
        in_time(flow.workflow.run(json!({})).values(values).into_future())
            .await
            .unwrap();
        let request = agent.requests().remove(0);
        // The agent sees the values of the caller and nothing that belongs to the workflow.
        let seen: Value = request.values.all_json().clone().into();
        assert_eq!(seen, json!({"forwarded_props": props}));
        assert!(request.options.tools.is_empty());
    }
}
