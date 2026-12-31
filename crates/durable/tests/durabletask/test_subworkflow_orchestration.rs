//! A workflow inside of another one: its start, its address and its result.

use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};

use crate::bench::{emitter, single, sink};

/// Two steps: `source` gives so many messages, and `sub-node` starts an inner workflow for each.
fn outer(times: usize, is_direct: bool) -> Workflow {
    let source = emitter("source", None, times);
    let mut sub = SubWorkflow::new("sub-node", &single("inner_wf", &sink("leaf")));
    if is_direct {
        sub = sub.direct_output();
    }
    let (sub, sink) = (sub.build().unwrap(), sink("sink"));
    let output = if is_direct { &sub } else { &sink };
    let build = WorkflowBuilder::new(&source).name("outer_wf");
    let build = build.output_from([output]).chain([&source, &sub, &sink]);
    build.build().unwrap()
}

/// Shows progress, and then gives an output.
fn showing() -> Workflow {
    let run = |text: String, ctx: Context<(), String>| {
        ctx.output(text);
        async { Ok(()) }
    };
    let step = |id: &str| Executor::function(id, run).unwrap();
    let start = Executor::function("start", |text: String, ctx: Context<String, String>| {
        ctx.output("progress".to_owned());
        ctx.send(text);
        async { Ok(()) }
    });
    let (start, end) = (start.unwrap(), step("end"));
    let build = WorkflowBuilder::new(&start)
        .name("inner_wf")
        .edge(&start, &end);
    let build = build.output_from([&end]).intermediate_from([&start]);
    let sub = SubWorkflow::new("sub-node", &build.build().unwrap());
    single("outer_wf", &sub.direct_output().build().unwrap())
}

/// Starts the outer workflow and does its first step.
async fn started(times: usize, is_direct: bool) -> (crate::bench::Bench, crate::bench::Turn) {
    let mut bench = crate::bench::Bench::new(move || outer(times, is_direct));
    let start = bench
        .start("outer_wf", "root", serde_json::json!("go"))
        .await;
    let turn = bench.step("root", start.only()).await;
    (bench, turn)
}

mod test_prepare_subworkflow_task {
    use agent_framework_durable::names::child_instance_id;
    use serde_json::json;

    use super::started;
    use crate::bench::Todo;

    #[tokio::test]
    async fn test_schedules_inner_orchestration_by_scoped_name() {
        let (_, turn) = started(1, false).await;
        let Todo::Child { name, instance, .. } = turn.only() else {
            panic!("an inner run: {turn:?}");
        };
        let child = child_instance_id("root", "sub-node", 0).unwrap();
        assert_eq!((name.as_str(), instance), ("dafx-inner_wf", &child));
    }

    #[tokio::test]
    async fn test_wraps_message_in_marker() {
        let (_, turn) = started(1, false).await;
        let expected = json!({
            "_durable_workflow_version": 2,
            "input": {
                "__subworkflow_input__": {"type": "string", "value": "source"},
                "__subworkflow_address__": {
                    "root_instance_id": "root",
                    "root_workflow_name": "outer_wf",
                    "request_path_prefix": "sub-node~0~",
                },
            },
        });
        assert_eq!(*turn.only().input(), expected);
    }
}

mod test_process_subworkflow_result {
    use serde_json::{Value, json};

    use super::{showing, started};
    use crate::bench::{Bench, Todo, Turn, child_completed};

    /// Gives this result as the end of the inner run.
    async fn result(is_direct: bool, result: Value) -> (Bench, Turn) {
        let (mut bench, turn) = started(1, is_direct).await;
        let Todo::Child { id, .. } = turn.only() else {
            panic!("an inner run: {turn:?}");
        };
        let turn = bench
            .feed("root", vec![child_completed(*id, &result)])
            .await;
        (bench, turn)
    }

    fn texts(texts: &[&str]) -> Vec<Value> {
        let texts = texts.iter();
        texts
            .map(|text| json!({"type": "string", "value": text}))
            .collect()
    }

    fn envelope(outputs: &[&str]) -> Value {
        json!({"__subworkflow_result__": true, "outputs": texts(outputs), "progress": []})
    }

    #[tokio::test]
    async fn test_default_routes_outputs_as_messages() {
        let (mut bench, turn) = result(false, json!(["a", "b"])).await;
        let data = turn.todo.iter().map(|todo| &todo.input()["delivery"]);
        let data: Vec<_> = data
            .map(|delivery| (&delivery["message"]["data"]["value"], &delivery["sources"]))
            .collect();
        let sources = json!(["sub-node"]);
        assert_eq!(data, [(&json!("a"), &sources), (&json!("b"), &sources)]);
        assert_eq!(bench.go_on("root", turn).await.texts(), ["a", "b"]);
    }

    #[tokio::test]
    async fn test_allow_direct_output_extends_parent_outputs() {
        let (_, turn) = result(true, json!(["x", "y"])).await;
        assert_eq!(
            (turn.texts(), turn.todo),
            (vec!["x".into(), "y".into()], vec![])
        );
    }

    #[tokio::test]
    async fn test_none_result_produces_no_outputs() {
        for is_direct in [false, true] {
            assert_eq!(result(is_direct, Value::Null).await.1.texts(), [""; 0]);
        }
    }

    #[tokio::test]
    async fn test_scalar_result_is_wrapped_as_single_output() {
        assert_eq!(result(true, json!("solo")).await.1.texts(), ["solo"]);
    }

    #[tokio::test]
    async fn test_envelope_outputs_routed_as_messages() {
        let (mut bench, turn) = result(false, envelope(&["a", "b"])).await;
        assert_eq!(turn.names(), ["dafx-outer_wf-sink"; 2]);
        assert_eq!(bench.go_on("root", turn).await.texts(), ["a", "b"]);
    }

    #[tokio::test]
    async fn test_envelope_allow_direct_output_extends_parent_outputs() {
        let (_, turn) = result(true, envelope(&["x", "y"])).await;
        assert_eq!(turn.texts(), ["x", "y"]);
    }

    #[tokio::test]
    async fn test_intermediate_events_bubbled_retagged_with_node_id() {
        let mut bench = Bench::new(showing);
        let turn = bench.run("outer_wf", "root", json!("out")).await;
        assert_eq!(turn.texts(), ["out"]);
        let events = turn.status["events"].as_array().unwrap().iter();
        let shown: Vec<_> = events
            .map(|event| &event["event"])
            .filter(|event| event["type"] == "intermediate")
            .map(|event| (&event["executor_id"], &event["data"]["value"]))
            .collect();
        assert_eq!(shown, [(&json!("sub-node"), &json!("progress"))]);
    }

    #[tokio::test]
    async fn test_non_intermediate_child_events_are_not_bubbled() {
        let mut bench = Bench::new(showing);
        let turn = bench.run("outer_wf", "root", json!("out")).await;
        let events = turn.events();
        let kinds: Vec<&str> = events.iter().map(|(kind, _)| kind.as_str()).collect();
        let expected = [
            "executor_invoked",
            "intermediate",
            "output",
            "executor_completed",
        ];
        assert_eq!(kinds, expected);
        assert!(events.iter().all(|(_, executor)| executor == "sub-node"));
    }
}

mod test_unpack_subworkflow_result {
    use serde_json::json;

    use super::started;
    use crate::bench::{Todo, child_completed};

    #[tokio::test]
    async fn test_envelope_with_missing_keys_degrades_gracefully() {
        // Only this program writes the envelope. One without its parts is an error, and no empty result.
        let (mut bench, turn) = started(1, true).await;
        let Todo::Child { id, .. } = turn.only() else {
            panic!("an inner run: {turn:?}");
        };
        let result = child_completed(*id, &json!({"__subworkflow_result__": true}));
        let turn = bench.feed("root", vec![result]).await;
        assert!(turn.failure().contains("wrong form"), "{turn:?}");
    }
}

mod test_subworkflow_input_unwrap {
    use serde_json::json;

    use crate::bench::{Bench, single, sink};

    #[tokio::test]
    async fn test_unwrap_ignores_non_marker_dict() {
        let mut bench = Bench::new(|| {
            let run = |data: serde_json::Value, ctx: super::Context<(), serde_json::Value>| {
                ctx.output(data);
                async { Ok(()) }
            };
            single("plain", &super::Executor::function("echo", run).unwrap())
        });
        let input = json!({"some": "data"});
        let turn = bench.run("plain", "root", input.clone()).await;
        assert_eq!(turn.outputs()[0].to_json().unwrap(), input);
    }

    #[tokio::test]
    async fn test_unwrap_ignores_non_dict() {
        let mut bench = Bench::new(|| single("plain", &sink("echo")));
        let turn = bench.run("plain", "root", json!("plain")).await;
        assert_eq!(turn.texts(), ["plain"]);
    }

    #[tokio::test]
    async fn test_coerce_initial_input_returns_unwrapped_inner() {
        let (mut bench, turn) = super::started(1, false).await;
        assert_eq!(bench.go_on("root", turn).await.texts(), ["source"]);
    }
}

mod test_resolve_workflow_address {
    use serde_json::json;

    use super::started;
    use crate::bench::Todo;

    #[tokio::test]
    async fn test_top_level_is_its_own_root_with_empty_prefix() {
        let mut bench = crate::bench::Bench::new(|| super::outer(1, false));
        let turn = bench
            .start("outer_wf", "top-instance", json!("plain input"))
            .await;
        let expected = json!({
            "root_instance_id": "top-instance",
            "root_workflow_name": "outer_wf",
            "request_path_prefix": "",
        });
        assert_eq!(turn.only().input()["place"], expected);
    }

    #[tokio::test]
    async fn test_child_inherits_address_from_marker() {
        let (mut bench, turn) = started(1, false).await;
        let Todo::Child {
            name,
            instance,
            input,
            ..
        } = turn.only()
        else {
            panic!("an inner run: {turn:?}");
        };
        let child = bench.start_as(name, instance, Some("root"), input).await;
        let place = &child.only().input()["place"];
        assert_eq!(*place, input["input"]["__subworkflow_address__"]);
    }
}

mod test_subworkflow_address_propagation {
    use agent_framework_durable::names::{child_instance_id, qualify_request_id};
    use serde_json::{Value, json};

    use super::{SubWorkflow, outer, single, started};
    use crate::bench::{Bench, Todo, Turn};

    /// The instance and the address of each inner run.
    fn children(turn: &Turn) -> Vec<(&String, &Value)> {
        let children = turn.todo.iter().map(|todo| match todo {
            Todo::Child {
                instance, input, ..
            } => (instance, &input["input"]["__subworkflow_address__"]),
            other => panic!("only inner runs: {other:?}"),
        });
        children.collect()
    }

    #[tokio::test]
    async fn test_fanout_prefixes_match_readside_qualification() {
        let (_, turn) = started(3, false).await;
        let children = children(&turn);
        assert_eq!(children.len(), 3);
        for (number, (instance, place)) in (0..).zip(children) {
            let path = place["request_path_prefix"].as_str().unwrap();
            let request = qualify_request_id("sub-node", number, "req-xyz");
            assert_eq!(format!("{path}req-xyz"), request);
            assert_eq!(place["root_instance_id"], "root");
            assert_eq!(place["root_workflow_name"], "outer_wf");
            assert_eq!(
                *instance,
                child_instance_id("root", "sub-node", number).unwrap()
            );
        }
    }

    #[tokio::test]
    async fn test_prefix_accumulates_when_already_nested() {
        let mut bench = Bench::new(|| {
            let sub = SubWorkflow::new("outer_node", &outer(2, false));
            single("pipeline", &sub.build().unwrap())
        });
        let turn = bench.start("pipeline", "root", json!("go")).await;
        let Todo::Child {
            name,
            instance,
            input,
            ..
        } = turn.only()
        else {
            panic!("an inner run: {turn:?}");
        };
        let turn = bench.start_as(name, instance, Some("root"), input).await;
        let turn = bench.step(instance, turn.only()).await;
        let paths = children(&turn)
            .into_iter()
            .map(|(_, place)| &place["request_path_prefix"]);
        let paths: Vec<_> = paths.collect();
        assert_eq!(
            paths,
            ["outer_node~0~sub-node~0~", "outer_node~0~sub-node~1~"]
        );
    }

    #[tokio::test]
    async fn test_readside_index_matches_dispatch_ordinal() {
        let (_, turn) = started(3, false).await;
        let children = children(&turn);
        let expected = json!({"sub-node": {
            "0": children[0].0, "1": children[1].0, "2": children[2].0,
        }});
        assert_eq!(turn.status["subworkflows"], expected);
    }
}
