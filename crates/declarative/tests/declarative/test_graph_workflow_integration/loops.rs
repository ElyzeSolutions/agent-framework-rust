//! `BreakLoop` and `ContinueLoop` in whole workflows.

mod test_graph_workflow_loop_control {
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::{
        CheckpointStorage as _, InMemoryCheckpointStorage, WorkflowEvent,
    };
    use futures_util::StreamExt as _;
    use serde_json::{Value, json};

    use crate::support::flow::Flow;

    fn send(text: &str) -> Value {
        json!({"kind": "SendActivity", "activity": text})
    }

    fn flow(actions: &Value) -> Flow {
        Flow::with(
            WorkflowFactory::new(),
            json!({"kind": "Workflow", "name": "loop_control", "actions": actions}),
        )
    }

    /// The events of a run, also from a stream. The outputs in the events are the outputs of the result.
    async fn events(flow: &Flow, streaming: bool) -> (Vec<WorkflowEvent>, Vec<String>) {
        let run = flow.workflow.run(json!({}));
        if !streaming {
            let result = in_time(run.into_future()).await.unwrap();
            return (result.events().to_vec(), result.outputs());
        }
        let mut stream = run.stream();
        let mut events = Vec::new();
        while let Some(event) = in_time(stream.next()).await {
            events.push(event.unwrap());
        }
        let outputs = events.iter().filter_map(|event| match event {
            WorkflowEvent::Output { data, .. } => data.get::<String>(),
            _ => None,
        });
        let outputs = outputs.collect();
        (events, outputs)
    }

    /// The outputs of a loop over 1, 2, 3 that leaves its body at one item.
    async fn leave_at(kind: &str, item: usize, streaming: bool) -> Vec<String> {
        let leave = json!({"kind": "If", "condition": format!("=Local.item = {item}"), "then": [{"kind": kind}]});
        let repeat = json!({"kind": "Foreach", "source": [1, 2, 3], "actions": [send("before"), leave, send("after")]});
        events(&flow(&json!([repeat, send("done")])), streaming)
            .await
            .1
    }

    #[tokio::test]
    async fn test_break_loop_stops_at_selected_item() {
        for item in 1..=3 {
            let mut expected = ["before", "after"].repeat(item - 1);
            expected.extend(["before", "done"]);
            for streaming in [false, true] {
                assert_eq!(leave_at("BreakLoop", item, streaming).await, expected);
            }
        }
    }

    #[tokio::test]
    async fn test_continue_loop_preserves_remaining_iterations() {
        for item in 1..=3 {
            let mut expected = Vec::new();
            for number in 1..=3 {
                expected.push("before");
                expected.extend((number != item).then_some("after"));
            }
            expected.push("done");
            for streaming in [false, true] {
                assert_eq!(leave_at("ContinueLoop", item, streaming).await, expected);
            }
        }
    }

    #[tokio::test]
    async fn test_break_loop_as_first_body_action() {
        for (source, stops) in [(json!([]), 0), (json!([1, 2, 3]), 1)] {
            let stop = json!({"kind": "BreakLoop", "id": "stop"});
            let repeat = json!({"kind": "Foreach", "source": source, "actions": [stop]});
            let flow = flow(&json!([repeat, send("done")]));
            for streaming in [false, true] {
                let (events, outputs) = events(&flow, streaming).await;
                assert_eq!(outputs, ["done"]);
                let stopped = events.iter().filter(|event| {
                    matches!(event, WorkflowEvent::ExecutorCompleted { executor_id, .. } if &**executor_id == "stop")
                });
                assert_eq!(stopped.count(), stops);
            }
        }
    }

    #[tokio::test]
    async fn test_nested_break_exits_only_inner_loop() {
        let inner = json!({
            "kind": "Foreach",
            "source": [10, 20, 30],
            "itemName": "inner",
            "actions": [send("inner"), {"kind": "BreakLoop"}],
        });
        let outer = json!({
            "kind": "Foreach",
            "source": [1, 2],
            "itemName": "outer",
            "actions": [send("outer-before"), inner, send("outer-after")],
        });
        let flow = flow(&json!([outer, send("done")]));
        let mut expected = ["outer-before", "inner", "outer-after"].repeat(2);
        expected.push("done");
        for streaming in [false, true] {
            assert_eq!(events(&flow, streaming).await.1, expected);
        }
    }

    #[tokio::test]
    async fn test_loop_control_restored_into_fresh_workflow() {
        let cases: [(&str, &[&str]); 2] = [
            ("BreakLoop", &["done"]),
            ("ContinueLoop", &["body", "body", "done"]),
        ];
        for (kind, expected) in cases {
            let control = json!({"kind": kind, "id": "control"});
            let repeat = json!({"kind": "Foreach", "id": "loop", "source": [1, 2, 3], "actions": [send("body"), control]});
            let actions = json!([repeat, send("done")]);
            let first = flow(&actions);
            first.run(json!({})).await;
            let mut saved = first.storage.list("loop_control").await.unwrap();
            saved.sort_by_key(|one| one.iteration_count);
            let saved = saved
                .into_iter()
                .find(|one| one.messages.contains_key("control"))
                .unwrap();

            let second = flow(&actions);
            let storage = InMemoryCheckpointStorage::new();
            storage.save(&saved).await.unwrap();
            let run = second.workflow.resume().checkpoint(&saved.checkpoint_id);
            let run = run.storage(std::sync::Arc::new(storage));
            let result = in_time(run.into_future()).await.unwrap();
            assert_eq!(result.outputs::<String>(), expected);
        }
    }
}
