mod test_serialization_workflow_classes {
    use agent_framework_workflows::{
        Condition, Edge, EdgeGroup, Executor, Selection, SubWorkflow, SwitchCase, WorkflowBuilder,
        internal_source,
    };
    use serde_json::{Value, json};

    use crate::helpers::text_executor;

    /// The JSON after a way through text.
    fn round(value: &Value) -> Value {
        serde_json::from_str(&value.to_string()).unwrap()
    }

    fn positive() -> Condition {
        Condition::new("is_positive", |number: &i64| *number > 0)
    }

    fn first() -> Selection {
        Selection::new("custom_selector", |_: &Value, targets: &[String]| {
            targets[..1].to_vec()
        })
    }

    fn id_starts(data: &Value, name: &str) {
        let id = data["id"].as_str().unwrap();
        assert!(id.starts_with(&format!("{name}/")), "{id}");
        assert_eq!(data["type"], name);
    }

    fn edge(source: &str, target: &str) -> Value {
        json!({"source_id": source, "target_id": target})
    }

    #[test]
    fn test_executor_serialization() {
        let data = round(&text_executor("test-executor").to_json());
        assert_eq!(data["id"], "test-executor");
        assert_eq!(data["type"], "StringExecutor");
    }

    #[test]
    fn test_edge_serialization() {
        let edge = Edge::new("source", "target", None).unwrap();
        let data = round(&edge.to_json());
        assert_eq!(data["source_id"], "source");
        assert_eq!(data["target_id"], "target");
        assert!(data.get("condition_name").is_none_or(Value::is_null));
    }

    #[test]
    fn test_edge_serialization_with_named_condition() {
        let edge = Edge::new("source", "target", Some(positive())).unwrap();
        let data = round(&edge.to_json());
        assert_eq!(data["source_id"], "source");
        assert_eq!(data["target_id"], "target");
        assert_eq!(data["condition_name"], "is_positive");
    }

    #[test]
    fn test_single_edge_group_serialization() {
        let group = EdgeGroup::single("source", "target", None).unwrap();
        let data = round(&group.to_json());
        id_starts(&data, "SingleEdgeGroup");
        assert_eq!(data["edges"], json!([edge("source", "target")]));
    }

    #[test]
    fn test_fan_out_edge_group_serialization() {
        let group = EdgeGroup::fan_out("source", ["target1", "target2"], None).unwrap();
        let data = round(&group.to_json());
        id_starts(&data, "FanOutEdgeGroup");
        assert_eq!(data["selection_func_name"], Value::Null);
        assert!(data.get("selection_func_name").is_some());
        let edges = json!([edge("source", "target1"), edge("source", "target2")]);
        assert_eq!(data["edges"], edges);
    }

    #[test]
    fn test_fan_out_edge_group_serialization_with_selection_func() {
        let group = EdgeGroup::fan_out("source", ["target1", "target2"], Some(first()));
        let data = round(&group.unwrap().to_json());
        assert_eq!(data["selection_func_name"], "custom_selector");
    }

    #[test]
    fn test_fan_in_edge_group_serialization() {
        let group = EdgeGroup::fan_in(["source1", "source2"], "target").unwrap();
        let data = round(&group.to_json());
        id_starts(&data, "FanInEdgeGroup");
        let edges = json!([edge("source1", "target"), edge("source2", "target")]);
        assert_eq!(data["edges"], edges);
    }

    fn switch() -> Value {
        let cases = vec![
            SwitchCase::Case {
                condition: positive(),
                target_id: "positive".to_owned(),
            },
            SwitchCase::Default {
                target_id: "default".to_owned(),
            },
        ];
        round(&EdgeGroup::switch("source", cases).unwrap().to_json())
    }

    #[test]
    fn test_switch_case_edge_group_serialization() {
        let data = switch();
        id_starts(&data, "SwitchCaseEdgeGroup");
        assert_eq!(data["cases"].as_array().unwrap().len(), 2);
        assert_eq!(data["cases"][0]["target_id"], "positive");
        assert_eq!(data["cases"][0]["type"], "Case");
        assert_eq!(data["cases"][1]["target_id"], "default");
        assert_eq!(data["cases"][1]["type"], "Default");
        // The conditions belong to the group, not to its edges.
        let edges = json!([edge("source", "positive"), edge("source", "default")]);
        assert_eq!(data["edges"], edges);
    }

    #[test]
    fn test_nested_workflow_executor_serialization() {
        let inner = text_executor("inner-exec");
        let inner = WorkflowBuilder::new(inner).max_iterations(10).build();
        let inner = SubWorkflow::new("inner-workflow-exec", &inner.unwrap());
        let inner = inner.build().unwrap();
        let middle = text_executor("middle-exec");
        let middle = WorkflowBuilder::new(&middle).edge(&middle, inner);
        let middle = middle.max_iterations(20).build().unwrap();
        let middle = SubWorkflow::new("middle-workflow-exec", &middle);
        let middle = middle.build().unwrap();
        let outer = text_executor("outer-exec");
        let outer = WorkflowBuilder::new(&outer).edge(&outer, &middle);
        let outer = outer.max_iterations(30).build().unwrap();

        let data = round(&outer.to_json());
        assert_eq!(data["start_executor_id"], "outer-exec");
        assert_eq!(data["max_iterations"], 30);
        assert_eq!(data["executors"]["outer-exec"]["id"], "outer-exec");
        let middle_data = &data["executors"]["middle-workflow-exec"];
        assert_eq!(*middle_data, round(&middle.to_json()));
        assert_eq!(middle_data["type"], "WorkflowExecutor");
        assert_eq!(middle_data["id"], "middle-workflow-exec");
        let workflow = &middle_data["workflow"];
        assert_eq!(workflow["start_executor_id"], "middle-exec");
        assert_eq!(workflow["max_iterations"], 20);
        assert_eq!(workflow["executors"]["middle-exec"]["id"], "middle-exec");
        let inner_data = &workflow["executors"]["inner-workflow-exec"];
        assert_eq!(inner_data["type"], "WorkflowExecutor");
        let workflow = &inner_data["workflow"];
        assert_eq!(workflow["start_executor_id"], "inner-exec");
        assert_eq!(workflow["max_iterations"], 10);
        assert_eq!(workflow["executors"]["inner-exec"]["id"], "inner-exec");
    }

    #[test]
    fn test_switch_case_edge_group_serialization_with_named_condition() {
        assert_eq!(switch()["cases"][0]["condition_name"], "is_positive");
    }

    #[test]
    fn test_workflow_serialization() {
        let (one, two) = (text_executor("executor1"), text_executor("executor2"));
        let workflow = WorkflowBuilder::new(&one).edge(&one, &two).build().unwrap();
        let data = round(&workflow.to_json());
        assert_eq!(data["start_executor_id"], "executor1");
        assert!(data["max_iterations"].is_u64() && data["id"].is_string());
        assert!(data["executors"]["executor1"].is_object());
        assert!(data["executors"]["executor2"].is_object());
        let groups = data["edge_groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1 + 2);
        for group in groups {
            let edges = group["edges"].as_array().unwrap();
            assert_eq!(edges.len(), 1);
            let source = edges[0]["source_id"].as_str().unwrap();
            let target = edges[0]["target_id"].as_str().unwrap();
            match group["type"].as_str().unwrap() {
                "SingleEdgeGroup" => assert_eq!((source, target), ("executor1", "executor2")),
                "InternalEdgeGroup" => assert_eq!(source, internal_source(target)),
                other => panic!("unexpected group {other}"),
            }
        }
    }

    #[test]
    fn test_workflow_serialization_excludes_non_serializable_fields() {
        let one = text_executor("executor1");
        let data = WorkflowBuilder::new(&one).build().unwrap().to_json();
        for private in ["_runner_context", "_state", "_runner"] {
            assert!(data.get(private).is_none());
        }
    }

    #[test]
    fn test_workflow_name_description_serialization() {
        let both = WorkflowBuilder::new(text_executor("e1"))
            .name("Test Pipeline")
            .description("Test workflow description")
            .build()
            .unwrap();
        assert_eq!(both.name(), "Test Pipeline");
        assert_eq!(both.description(), Some("Test workflow description"));
        let data = round(&both.to_json());
        assert_eq!(data["name"], "Test Pipeline");
        assert_eq!(data["description"], "Test workflow description");

        let none = WorkflowBuilder::new(text_executor("e2")).build().unwrap();
        assert_ne!(none.name(), "");
        assert_eq!(none.description(), None);
        assert!(none.to_json().get("description").is_none());

        let build = WorkflowBuilder::new(text_executor("e3")).name("Named Only");
        let data = build.build().unwrap().to_json();
        assert_eq!(data["name"], "Named Only");
        assert!(data.get("description").is_none());
    }

    #[test]
    fn test_executor_field_validation() {
        assert_eq!(text_executor("valid-id").id(), "valid-id");
        let empty = Executor::builder("")
            .on(|_: String, _: agent_framework_workflows::Context| async { Ok(()) });
        assert!(empty.build().is_err());
    }

    #[test]
    fn test_edge_field_validation() {
        let edge = Edge::new("source", "target", None).unwrap();
        assert_eq!((edge.source_id(), edge.target_id()), ("source", "target"));
        assert!(Edge::new("", "target", None).is_err());
        assert!(Edge::new("source", "", None).is_err());
    }
}

use std::collections::BTreeSet;

use agent_framework_workflows::{Condition, Context, Executor, Switch, WorkflowBuilder};
use serde_json::{Value, json};

use crate::helpers::{text_aggregator, text_executor};

#[test]
fn test_comprehensive_edge_groups_workflow_serialization() {
    let names = [
        "router",
        "proc_a",
        "proc_b",
        "hub",
        "parallel_1",
        "parallel_2",
    ];
    let [router, a, b, hub, one, two] = names.map(text_executor);
    let aggregator = text_aggregator("aggregator");
    let short = Condition::new("short", |text: &String| text.len() < 10);
    let workflow = WorkflowBuilder::new(&router)
        .switch(&router, Switch::new().case(short, &a).otherwise(&b))
        .edge(&a, &hub)
        .edge(&b, &hub)
        .fan_out(&hub, [&one, &two])
        .fan_in([&one, &two], &aggregator)
        .build()
        .unwrap();
    let data: Value = serde_json::from_str(&workflow.to_json().to_string()).unwrap();
    assert_eq!(data["start_executor_id"], "router");
    let executors: BTreeSet<&str> = data["executors"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected: BTreeSet<&str> = names.into();
    expected.insert("aggregator");
    assert_eq!(executors, expected);
    let groups = data["edge_groups"].as_array().unwrap();
    for (kind, count, edges) in [
        ("SwitchCaseEdgeGroup", 1, 2),
        ("FanOutEdgeGroup", 1, 2),
        ("FanInEdgeGroup", 1, 2),
        ("SingleEdgeGroup", 2, 1),
    ] {
        let found: Vec<&Value> = groups.iter().filter(|one| one["type"] == kind).collect();
        assert_eq!(found.len(), count, "{kind}");
        for group in found {
            assert!(group["id"].as_str().unwrap().starts_with(kind));
            let all = group["edges"].as_array().unwrap();
            assert_eq!(all.len(), edges, "{kind}");
            for edge in all {
                assert_ne!(edge["source_id"].as_str().unwrap(), "");
                assert_ne!(edge["target_id"].as_str().unwrap(), "");
            }
        }
    }
}

#[test]
fn test_to_dict_preserves_compatibility_wire_keys_for_output_designation() {
    let [start, progress, last] = ["start", "progress", "final"].map(|id| {
        let handler = |text: String, ctx: Context<String, String>| async move {
            ctx.output(text.clone());
            ctx.send(text);
            Ok(())
        };
        Executor::function(id, handler).unwrap()
    });
    let workflow = WorkflowBuilder::new(&start)
        .output_from([&last])
        .intermediate_from([&progress])
        .chain([&start, &progress, &last])
        .build()
        .unwrap();
    let data = workflow.to_json();
    assert_eq!(data["output_executors"], json!(["final"]));
    assert_eq!(data["intermediate_executors"], json!(["progress"]));
    assert!(data.get("output_from").is_none());
    assert!(data.get("intermediate_output_from").is_none());
}
