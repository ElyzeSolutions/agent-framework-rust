mod test_executor_kwargs_forwarding {
    use std::sync::Arc;

    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::{CheckpointStorage as _, FileCheckpointStorage, RunValues};
    use serde_json::{Value, json};
    use tempfile::tempdir;

    use crate::support::agents::Scripted;
    use crate::support::flow::{Flow, say};

    fn call(id: &str, agent: &str) -> Value {
        json!({"kind": "InvokeAzureAgent", "id": id, "agent": agent, "input": "hello"})
    }

    fn seen(agent: &Scripted) -> Value {
        agent.requests()[0].values.all_json().clone().into()
    }

    #[tokio::test]
    async fn test_workflow_run_resolves_executor_kwargs() {
        let (first, second) = (Scripted::saying("1"), Scripted::saying("2"));
        let factory = WorkflowFactory::new()
            .shared_agent("agent_0", first.shared())
            .shared_agent("agent_1", second.shared());
        let actions = [call("agent1", "agent_0"), call("sibling", "agent_1")];
        let flow = Flow::with(factory, json!({"actions": actions}));
        let values = RunValues::new()
            .with("shared", "G")
            .with("overridden", "global")
            .with_for("agent1", "specific", "A")
            .with_for("agent1", "overridden", "specific");
        in_time(flow.workflow.run(json!({})).values(values).into_future())
            .await
            .unwrap();
        let expected = json!({"shared": "G", "specific": "A", "overridden": "specific"});
        assert_eq!(seen(&first), expected);
        assert_eq!(
            seen(&second),
            json!({"shared": "G", "overridden": "global"})
        );
    }

    #[tokio::test]
    async fn test_workflow_run_kwargs_survive_file_checkpoint_restore() {
        let folder = tempdir().unwrap();
        let storage = Arc::new(FileCheckpointStorage::new(folder.path()).unwrap());
        let build = || {
            let agent = Scripted::saying("response");
            let factory = WorkflowFactory::new()
                .shared_agent("checkpoint_agent", agent.shared())
                .checkpoints(Arc::<FileCheckpointStorage>::clone(&storage));
            let pause = json!({
                "kind": "RequestExternalInput",
                "id": "pause",
                "prompt": "Continue?",
                "variable": "Local.answer",
            });
            let actions = json!([pause, call("sibling", "checkpoint_agent")]);
            let definition = json!({"name": "checkpoint", "actions": actions}).into();
            (factory.workflow_from_value(&definition).unwrap(), agent)
        };
        let (workflow, _) = build();
        let values = RunValues::new()
            .with("shared", "G")
            .with_for("sibling", "specific", "S");
        let paused = in_time(workflow.run(json!({})).values(values).into_future())
            .await
            .unwrap();
        let id = paused.requests()[0].request_id.clone();
        let saved = storage.latest("checkpoint").await.unwrap().unwrap();

        let (workflow, agent) = build();
        let run = workflow.resume().checkpoint(&saved.checkpoint_id);
        let resumed = in_time(run.into_future()).await.unwrap();
        assert_eq!(resumed.requests()[0].request_id, id);
        in_time(workflow.resume().answer(&id, say("yes")).into_future())
            .await
            .unwrap();
        assert_eq!(seen(&agent), json!({"shared": "G", "specific": "S"}));
    }

    #[tokio::test]
    async fn test_invoke_agent_forwards_kwargs() {
        let agent = Scripted::saying("response text");
        let factory = WorkflowFactory::new().shared_agent("test_agent", agent.shared());
        let flow = Flow::with(factory, json!({"actions": [call("call", "test_agent")]}));
        let service = json!({"endpoint": "http://test"});
        let values = RunValues::new()
            .with("user_token", "abc123")
            .with("service_config", service.clone());
        let result = in_time(flow.workflow.run(json!({})).values(values).into_future()).await;
        assert_eq!(result.unwrap().outputs::<String>(), ["response text"]);
        assert_eq!(
            seen(&agent),
            json!({"user_token": "abc123", "service_config": service})
        );
    }
}
