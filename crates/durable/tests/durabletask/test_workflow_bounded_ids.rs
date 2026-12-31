use std::collections::BTreeSet;

use agent_framework_durable::WorkflowClient;
use agent_framework_durable::names::{check_instance_id, child_instance_id};
use agent_framework_durable::workflow::WorkflowPlace;
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow};
use serde_json::{Value, json};

use crate::bench::{Bench, Board, Notes, Todo, single, sink};

const VECTORS: [(&str, &str, u64, &str); 5] = [
    (
        "root",
        "child",
        0,
        "dafxsw_v1_530d1d0c46964f652725aaddecffc73327b1c7d5fd72c7d8fb9ca520a76b1ca1",
    ),
    (
        "a::b",
        "c",
        0,
        "dafxsw_v1_e5f4227feaab43d029d6f60e12f1c61dd4b35aa91e5cbeabaf42c7043230784d",
    ),
    (
        "a",
        "b::c",
        0,
        "dafxsw_v1_5bd174427b79fa51e5b3c10f4a6a690bc3ee9e5e428c006480b025a195ca974a",
    ),
    (
        "ROOT",
        "review",
        12,
        "dafxsw_v1_8d81eadbd0c44a5f607c6255211f4d4e58fad5bd3bba767d90c3861661b90292",
    ),
    (
        "root",
        "世界",
        7,
        "dafxsw_v1_6ecef511d82bb0acb909562db296ad85106a3e09c8a26d462326f404b72bec3e",
    ),
];

#[test]
fn test_literal_cross_language_vectors() {
    for (parent, executor, ordinal, expected) in VECTORS {
        assert_eq!(
            child_instance_id(parent, executor, ordinal).unwrap(),
            expected
        );
        assert_eq!(expected.len(), 74);
        check_instance_id(expected).unwrap();
    }
}

#[test]
fn test_component_boundaries_case_and_unicode_are_not_normalized() {
    let parts = [
        ("a::b", "c", 0),
        ("a", "b::c", 0),
        ("root", "child", 0),
        ("Root", "child", 0),
        ("root", "Child", 0),
        ("root", "child", 1),
        ("root", "é", 0),
        ("root", "e\u{301}", 0),
    ];
    let ids: BTreeSet<_> = parts
        .iter()
        .map(|(p, e, n)| child_instance_id(p, e, *n).unwrap())
        .collect();
    assert_eq!(ids.len(), parts.len());
}

#[test]
fn test_long_names_and_deep_children_do_not_grow_physical_ids() {
    let mut parent = "r".repeat(100);
    let executor = "世界::".repeat(32);
    let mut seen = BTreeSet::new();
    for ordinal in 0..200 {
        let child = child_instance_id(&parent, &executor, ordinal).unwrap();
        assert_eq!(child.len(), 74);
        check_instance_id(&child).unwrap();
        assert!(seen.insert(child.clone()));
        parent = child;
    }
}

#[test]
fn test_invalid_parent_rejected() {
    assert!(child_instance_id("", "child", 0).is_err());
}

#[test]
fn test_invalid_executor_rejected() {
    for executor in ["", "bad~id", &"x".repeat(129)] {
        assert!(
            child_instance_id("root", executor, 0).is_err(),
            "{executor}"
        );
    }
}

/// A leaf that notes where it is, inside of the executor with this id.
fn placed(executor: &str, notes: &Notes) -> Workflow {
    let notes = notes.clone();
    let echo = move |message: Value, ctx: Context<(), Value>| {
        let values = ctx.values().unwrap();
        let place = values.get::<WorkflowPlace>().unwrap();
        notes.add(format!("{} {}", place.instance, place.request_id("ask")));
        ctx.output(message);
        async { Ok(()) }
    };
    let leaf = single("leaf", &Executor::function("echo", echo).unwrap());
    let child = SubWorkflow::new(executor, &leaf).direct_output();
    single("bounded-root", &child.build().unwrap())
}

/// The id of the run and the id of the executor together are too long for the scheduler.
#[tokio::test]
async fn test_registered_child_dispatch_bounds_the_107_character_concat_case() {
    let (root, executor) = ("r".repeat(32), "e".repeat(70));
    assert!(check_instance_id(&format!("{root}::{executor}::0")).is_err());
    let notes = Notes::default();
    let (kept, id) = (notes.clone(), executor.clone());
    let mut bench = Bench::new(move || placed(&id, &kept));
    let turn = bench
        .start("bounded-root", &root, json!({"business": true}))
        .await;
    let Todo::Child { instance, .. } = turn.only() else {
        panic!("an inner run: {turn:?}");
    };
    let expected = child_instance_id(&root, &executor, 0).unwrap();
    assert_eq!((instance, instance.len()), (&expected, 74));
    let end = bench.go_on(&root, turn).await;
    let output: Value = end.outputs()[0].get().unwrap();
    assert_eq!(output, json!({"business": true}));
    assert_eq!(notes.all(), [format!("{root} {executor}~0~ask")]);
    bench.same_after_restart(&root, &end).await;
}

#[tokio::test]
async fn test_provenance_reconstructs_every_physical_hop_without_changing_semantic_path() {
    let root = "r".repeat(100);
    let first = child_instance_id(&root, "child::世界", 5).unwrap();
    let second = child_instance_id(&first, "grand hop", 9).unwrap();
    let input = json!({"_durable_workflow_version": 2, "input": {
        "__subworkflow_input__": {"type": "text", "value": "inside"},
        "__subworkflow_address__": {
            "root_instance_id": root,
            "root_workflow_name": "root",
            "request_path_prefix": "child::世界~5~grand hop~9~",
        },
    }});
    let mut bench = Bench::new(|| single("leaf", &sink("echo")));
    for (parent, instance, is_right) in [
        (Some(&*first), &*second, true),
        (Some(&*root), &*second, false),
        (None, &*second, false),
        (Some(&*first), "other", false),
    ] {
        let turn = bench.start_as("dafx-leaf", instance, parent, &input).await;
        assert_eq!(
            turn.todo.len(),
            usize::from(is_right),
            "{parent:?}: {turn:?}"
        );
        assert_eq!(turn.end.is_none(), is_right);
    }
}

fn client() -> (WorkflowClient, Board) {
    let board = Board::default();
    let client = WorkflowClient::new(board.clone(), "flow").unwrap();
    (client, board)
}

#[tokio::test]
async fn test_scheduler_roots_are_preserved_verbatim() {
    let (client, board) = client();
    let ids = [
        "r",
        &"r".repeat(100),
        "Case sensitive",
        "a::b",
        "~._-",
        " root ",
    ];
    for id in ids {
        client.start_as(id, json!({"input": "data"})).await.unwrap();
    }
    let new = client.start(json!({"input": "data"})).await.unwrap();
    let started = board.started();
    let known: Vec<&str> = started.iter().map(|start| start.id.as_str()).collect();
    assert_eq!(known, [&ids[..], &[&*new]].concat());
    for start in &started {
        assert_eq!(start.name, "dafx-flow");
        let input = json!({"_durable_workflow_version": 2, "input": {"input": "data"}});
        assert_eq!(start.input, Some(input));
    }
}

#[tokio::test]
async fn test_scheduler_invalid_roots_rejected_before_scheduling() {
    let (client, board) = client();
    let long = "r".repeat(101);
    let spaces = " ".repeat(100);
    for id in [
        "",
        " ",
        &spaces,
        &long,
        "@reserved",
        "非ASCII",
        "a\n",
        "a\x7f",
    ] {
        client.start_as(id, "go").await.unwrap_err();
    }
    assert_eq!(board.started().len(), 0);
}

#[tokio::test]
async fn test_scheduler_root_guard_precedes_input_validation() {
    let (client, board) = client();
    let error = client.start_as("@reserved", f64::NAN).await.unwrap_err();
    assert!(!error.message().contains("finite"), "{error}");
    let error = client.start_as("valid-root", f64::NAN).await.unwrap_err();
    assert!(error.message().contains("finite"), "{error}");
    assert_eq!(board.started().len(), 0);
}
