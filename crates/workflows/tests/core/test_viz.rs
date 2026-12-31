//! Python: `core/tests/workflow/test_viz.py`.

use std::collections::HashSet;

use agent_framework_workflows::{
    Condition, Context, DrawingFormat, Executor, SubWorkflow, Workflow, WorkflowBuilder,
};
use regex::Regex;

use crate::helpers::{TempFolder, text_aggregator};

/// Executors with these ids, one after the other.
fn chain(ids: &[&str]) -> Workflow {
    let executors: Vec<Executor> = ids.iter().map(|id| silent(id)).collect();
    let mut build = WorkflowBuilder::new(&executors[0]);
    for pair in executors.windows(2) {
        build = build.edge(&pair[0], &pair[1]);
    }
    build.build().unwrap()
}

/// An executor that can send text, but does nothing.
fn silent(id: &str) -> Executor {
    Executor::function(id, |_: String, _: Context<String>| async { Ok(()) }).unwrap()
}

fn wrap(id: &str, inner: &Workflow) -> Executor {
    let handler = SubWorkflow::new(id, inner);
    handler.build().unwrap()
}

/// All first groups of the matches.
fn found<'a>(pattern: &str, text: &'a str) -> Vec<&'a str> {
    let pattern = Regex::new(pattern).unwrap();
    let all = pattern.captures_iter(text);
    all.map(|one| one.get(1).unwrap().as_str()).collect()
}

fn nodes(mermaid: &str) -> Vec<&str> {
    found(r#"(?m)^\s*([A-Za-z][A-Za-z0-9_]*)\[""#, mermaid)
}

fn boxes(mermaid: &str) -> Vec<&str> {
    found(r"(?m)^\s*subgraph ([A-Za-z][A-Za-z0-9_]*)$", mermaid)
}

fn arrows(mermaid: &str) -> Vec<(&str, &str)> {
    let pattern = r"(?m)^\s*([A-Za-z][A-Za-z0-9_]*) --> ([A-Za-z][A-Za-z0-9_]*);$";
    let all = Regex::new(pattern).unwrap();
    let all = all.captures_iter(mermaid);
    all.map(|one| (one.get(1).unwrap().as_str(), one.get(2).unwrap().as_str()))
        .collect()
}

fn unique<'a>(items: &[&'a str]) -> HashSet<&'a str> {
    items.iter().copied().collect()
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part} in {text}");
    }
}

#[test]
fn test_workflow_viz_to_digraph() {
    let dot = chain(&["executor1", "executor2"]).drawing().to_dot();
    let parts = [
        "digraph Workflow {",
        "\"executor1\"",
        "\"executor2\"",
        "\"executor1\" -> \"executor2\"",
        "fillcolor=lightgreen",
        "(Start)",
    ];
    has(&dot, &parts);
}

/// The path has no extension, so it gets the one of the format.
#[test]
fn test_workflow_viz_export_dot() {
    let folder = TempFolder::new();
    let workflow = chain(&["executor1", "executor2"]);
    let path = folder.0.join("drawing");
    let path = workflow.drawing().save(DrawingFormat::Dot, path).unwrap();
    assert_eq!(path.extension().unwrap(), "dot");
    let text = std::fs::read_to_string(path).unwrap();
    has(
        &text,
        &["digraph Workflow {", "\"executor1\" -> \"executor2\""],
    );
}

#[test]
fn test_workflow_viz_export_dot_with_filename() {
    let folder = TempFolder::new();
    let wanted = folder.0.join("test_workflow.dot");
    let workflow = chain(&["executor1", "executor2"]);
    let path = workflow.drawing().save(DrawingFormat::Dot, &wanted);
    assert_eq!(path.unwrap(), wanted);
    let text = std::fs::read_to_string(wanted).unwrap();
    has(
        &text,
        &["digraph Workflow {", "\"executor1\" -> \"executor2\""],
    );
}

#[test]
fn test_workflow_viz_complex_workflow() {
    let [start, one, two, end] = ["start", "middle1", "middle2", "end"].map(silent);
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &one)
        .edge(&start, &two)
        .edge(&one, &end)
        .edge(&two, &end);
    let dot = build.build().unwrap().drawing().to_dot();
    let parts = [
        "\"start\" -> \"middle1\"",
        "\"start\" -> \"middle2\"",
        "\"middle1\" -> \"end\"",
        "\"middle2\" -> \"end\"",
        "fillcolor=lightgreen",
    ];
    has(&dot, &parts);
}

/// Python skips this test without Graphviz. Here a small script takes its place.
#[cfg(unix)]
#[test]
fn test_workflow_viz_export_svg() {
    use std::os::unix::fs::PermissionsExt as _;

    let folder = TempFolder::new();
    let program = folder.0.join("dot-for-a-test");
    let script = "#!/bin/sh\n[ \"$1\" = -Tsvg ] || exit 3\ncat > \"${2#-o}\"\n";
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let workflow = chain(&["executor1", "executor2"]);
    let drawing = workflow.drawing().graphviz(&program);
    let path = drawing.save(DrawingFormat::Svg, folder.0.join("picture"));
    let path = path.unwrap();
    assert_eq!(path.extension().unwrap(), "svg");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), drawing.to_dot());
    let error = drawing.save(DrawingFormat::Png, folder.0.join("picture"));
    assert!(error.unwrap_err().message().contains("Graphviz failed"));
    // The text for the program does not stay.
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 2);
}

#[test]
fn test_workflow_viz_unsupported_format() {
    let error = "invalid".parse::<DrawingFormat>().unwrap_err();
    assert!(error.message().contains("Unsupported format: invalid"));
    let workflow = chain(&["executor1", "executor2"]);
    let error = workflow.drawing().save(DrawingFormat::Svg, "picture.png");
    let error = error.unwrap_err();
    assert_eq!(
        error.message(),
        "File extension .png doesn't match format svg"
    );
}

#[test]
fn test_workflow_viz_graphviz_binary_not_found() {
    let folder = TempFolder::new();
    let workflow = chain(&["executor1", "executor2"]);
    let drawing = workflow.drawing().graphviz(folder.0.join("no-program"));
    let error = drawing.save(DrawingFormat::Svg, folder.0.join("picture.svg"));
    let error = error.unwrap_err();
    let text = "The graphviz executables are not found";
    assert!(error.message().contains(text), "{error}");
}

fn only_if_foo() -> Condition {
    Condition::new("only_if_foo", |text: &String| text == "foo")
}

#[test]
fn test_workflow_viz_conditional_edge() {
    let [start, mid, end] = ["start", "mid", "end"].map(silent);
    let build = WorkflowBuilder::new(&start)
        .edge_when(&start, &mid, only_if_foo())
        .edge(&mid, &end);
    let dot = build.build().unwrap().drawing().to_dot();
    let conditional = "\"start\" -> \"mid\" [style=dashed, label=\"conditional\"];";
    has(&dot, &[conditional, "\"mid\" -> \"end\";"]);
}

/// Two executors that wait for each other before the last one.
fn joined() -> Workflow {
    let [start, one, two] = ["start", "s1", "s2"].map(silent);
    let build = WorkflowBuilder::new(&start)
        .fan_out(&start, [&one, &two])
        .fan_in([&one, &two], text_aggregator("t"));
    build.build().unwrap()
}

#[test]
fn test_workflow_viz_fan_in_edge_group() {
    let dot = joined().drawing().to_dot();
    let found = found(
        r#"(?m)^\s*"([^"]+)" \[shape=ellipse.*label="fan-in"\];$"#,
        &dot,
    );
    let [join] = found.as_slice() else {
        panic!("one join: {found:?}");
    };
    let parts = [
        format!("\"s1\" -> \"{join}\";"),
        format!("\"s2\" -> \"{join}\";"),
        format!("\"{join}\" -> \"t\";"),
    ];
    has(&dot, &parts.each_ref().map(String::as_str));
    assert!(!dot.contains("\"s1\" -> \"t\"") && !dot.contains("\"s2\" -> \"t\""));
}

#[test]
fn test_workflow_viz_to_mermaid_basic() {
    let mermaid = chain(&["executor1", "executor2"]).drawing().to_mermaid();
    let parts = [
        "executor1[\"executor1 (Start)\"]",
        "executor2[\"executor2\"]",
        "executor1 --> executor2",
    ];
    has(&mermaid, &parts);
}

#[test]
fn test_workflow_viz_mermaid_conditional_edge() {
    let (start, mid) = (silent("start"), silent("mid"));
    let build = WorkflowBuilder::new(&start).edge_when(&start, &mid, only_if_foo());
    let mermaid = build.build().unwrap().drawing().to_mermaid();
    has(&mermaid, &["start -. conditional .-> mid"]);
}

#[test]
fn test_workflow_viz_mermaid_fan_in_edge_group() {
    let mermaid = joined().drawing().to_mermaid();
    let found = found(r"(?m)^\s*(\S+)\(\(fan-in\)\)$", &mermaid);
    let [join] = found.as_slice() else {
        panic!("one join: {found:?}");
    };
    let arrows = arrows(&mermaid);
    for arrow in [("s1", *join), ("s2", *join), (*join, "t")] {
        assert!(arrows.contains(&arrow), "{mermaid}");
    }
    assert!(!arrows.contains(&("s1", "t")) && !arrows.contains(&("s2", "t")));
}

/// A workflow around another one with two executors.
fn basic_sub_workflow() -> Workflow {
    let (start, end) = (silent("main_executor"), silent("final_executor"));
    let inner = wrap("workflow_executor_1", &chain(&["sub_exec1", "sub_exec2"]));
    let build = WorkflowBuilder::new(&start).edge(&start, &inner);
    build.edge(&inner, &end).build().unwrap()
}

#[test]
fn test_workflow_viz_sub_workflow_digraph() {
    let dot = basic_sub_workflow().drawing().to_dot();
    let parts = [
        "main_executor",
        "final_executor",
        "subgraph cluster_",
        "sub-workflow: workflow_executor_1",
        "\"workflow_executor_1/sub_exec1\" -> \"workflow_executor_1/sub_exec2\"",
    ];
    has(&dot, &parts);
}

#[test]
fn test_workflow_viz_sub_workflow_mermaid() {
    let mermaid = basic_sub_workflow().drawing().to_mermaid();
    let parts = [
        "main_executor",
        "final_executor",
        "subgraph workflow_executor_1",
        "end",
        "workflow_executor_1__sub_exec1",
        "workflow_executor_1__sub_exec2",
    ];
    has(&mermaid, &parts);
}

#[test]
fn test_workflow_viz_nested_sub_workflows() {
    let around = |id: &str, inner: &Executor| {
        let start = silent(id);
        let build = WorkflowBuilder::new(&start).edge(&start, inner);
        build.build().unwrap()
    };
    let inner = wrap("inner_wf_exec", &chain(&["inner_exec"]));
    let middle = wrap("middle_wf_exec", &around("middle_exec", &inner));
    let dot = around("outer_exec", &middle).drawing().to_dot();
    has(&dot, &["outer_exec", "middle_wf_exec", "inner_wf_exec"]);
    assert_eq!(dot.matches("subgraph cluster_").count(), 2);
}

/// An id that Mermaid allows stays as it is.
fn keeps_good_ids(ids: &[&str], nodes: &[&str]) {
    let good = Regex::new("^[A-Za-z][A-Za-z0-9_]*$").unwrap();
    for (id, node) in ids.iter().zip(nodes) {
        assert!(!good.is_match(id) || id == node, "{id} is {node}");
    }
}

#[test]
fn test_workflow_viz_mermaid_distinct_executor_ids() {
    let cases: [&[&str]; 7] = [
        &["step-a", "step_a"],
        &["step a", "step-a", "step_a", "step_a_2"],
        &["步骤甲", "步骤乙"],
        &["1step", "n_1step"],
        &["_step", "n__step"],
        &["step-a", "step_b"],
        &["step_a", "step_b"],
    ];
    for ids in cases {
        let workflow = chain(ids);
        let mermaid = workflow.drawing().to_mermaid();
        let nodes = nodes(&mermaid);
        assert_eq!(nodes.len(), ids.len());
        assert_eq!(unique(&nodes).len(), ids.len());
        let labels = found(r#"(?m)\["([^"\n]*)"\];$"#, &mermaid);
        assert_eq!(labels[0], format!("{} (Start)", ids[0]));
        assert_eq!(labels[1..], ids[1..]);
        let steps: Vec<_> = nodes.windows(2).map(|pair| (pair[0], pair[1])).collect();
        assert_eq!(arrows(&mermaid), steps);
        assert_eq!(mermaid, workflow.drawing().to_mermaid());
        keeps_good_ids(ids, &nodes);
    }
}

#[test]
fn test_workflow_viz_empty_executor_id_rejected() {
    let build = Executor::function("", |_: String, _: Context| async { Ok(()) });
    let error = build.unwrap_err().to_string();
    assert!(error.contains("Executor ID must be a non-empty string"));
}

#[test]
fn test_workflow_viz_mermaid_subgraph_id_collisions() {
    let ids = ["container-a", "container_a"];
    let inner = ids.map(|id| wrap(id, &chain(&["step-a", "step_a"])));
    let start = silent("start");
    let build = WorkflowBuilder::new(&start).fan_out(&start, &inner);
    let mermaid = build.build().unwrap().drawing().to_mermaid();
    let nodes = nodes(&mermaid);
    assert_eq!((nodes.len(), unique(&nodes).len()), (7, 7));
    let names = boxes(&mermaid);
    assert_eq!((names.len(), unique(&names).len()), (2, 2));
    let parts: Vec<&str> = mermaid.split("  subgraph ").skip(1).collect();
    for (id, part) in ids.iter().zip(parts) {
        let own = format!(r#"([A-Za-z][A-Za-z0-9_]*)\["{id}"\];"#);
        let own = found(&own, &mermaid)[0];
        assert!(part.starts_with(own));
        let inside = self::nodes(part);
        assert_eq!(arrows(part), [(inside[0], inside[1])]);
        assert!(arrows(&mermaid).contains(&("start", own)));
    }
}

#[test]
fn test_workflow_viz_mermaid_namespace_collision() {
    let (start, inner) = (
        silent("container__child"),
        wrap("container", &chain(&["child"])),
    );
    let build = WorkflowBuilder::new(&start).edge(&start, &inner);
    let mermaid = build.build().unwrap().drawing().to_mermaid();
    let nodes = nodes(&mermaid);
    assert_eq!((nodes.len(), unique(&nodes).len()), (3, 3));
    let parts = [
        "container__child[\"container__child (Start)\"];",
        "container__child --> container;",
    ];
    has(&mermaid, &parts);
}

/// Two boxes with the same content: a workflow with one executor `inner`, which is the given workflow.
fn left_and_right(start: &str, leaf: &Workflow) -> Workflow {
    let sides = ["left", "right"].map(|id| {
        let inner = wrap("inner", leaf);
        wrap(id, &WorkflowBuilder::new(&inner).build().unwrap())
    });
    let start = silent(start);
    let build = WorkflowBuilder::new(&start).fan_out(&start, &sides);
    build.build().unwrap()
}

#[test]
fn test_workflow_viz_mermaid_nested_namespace_collision() {
    let workflow = left_and_right("start", &chain(&["leaf"]));
    let mermaid = workflow.drawing().to_mermaid();
    let (nodes, boxes) = (nodes(&mermaid), boxes(&mermaid));
    assert_eq!((nodes.len(), unique(&nodes).len()), (7, 7));
    assert_eq!((boxes.len(), unique(&boxes).len()), (4, 4));
    assert_eq!(mermaid, workflow.drawing().to_mermaid());
}

#[test]
fn test_workflow_viz_mermaid_fan_in_id_collision() {
    let draw = |other: &str| {
        let [start, source, other] = ["start", "source", other].map(silent);
        let build = WorkflowBuilder::new(&start)
            .edge(&start, &source)
            .edge(&start, &other)
            .fan_in([&start, &source], text_aggregator("target"));
        build.build().unwrap().drawing().to_mermaid()
    };
    let joins = r"(?m)^\s*([A-Za-z][A-Za-z0-9_]*)\(\(fan-in\)\)$";
    let first = draw("other");
    let ordinary = found(joins, &first)[0];
    assert!(ordinary.starts_with("fan_in__target__"));
    let mermaid = draw(ordinary);
    let joins = found(joins, &mermaid);
    let mut all = nodes(&mermaid);
    all.extend(&joins);
    assert_eq!((joins.len(), unique(&all).len()), (1, 5));
    has(&mermaid, &[&format!("{ordinary}[\"{ordinary}\"];")]);
    let arrows = arrows(&mermaid);
    for arrow in [
        ("start", joins[0]),
        ("source", joins[0]),
        (joins[0], "target"),
    ] {
        assert!(arrows.contains(&arrow), "{mermaid}");
    }
}

#[test]
fn test_workflow_viz_mermaid_internal_endpoints() {
    let cases = [
        ["start", "target", "finish"],
        ["foo", "internal:foo", "internal:internal:foo"],
        ["step-a", "internal_step_a", "internal_step_a_2"],
        ["1step", "internal_1step", "internal_1step_2"],
    ];
    for ids in cases {
        for with_internal in [false, true] {
            let workflow = chain(&ids);
            let drawing = workflow.drawing();
            let drawing = if with_internal {
                drawing.internal_edges()
            } else {
                drawing
            };
            let mermaid = drawing.to_mermaid();
            let nodes = nodes(&mermaid);
            assert_eq!((nodes.len(), unique(&nodes).len()), (3, 3));
            keeps_good_ids(&ids, &nodes);
            let steps = [(nodes[0], nodes[1]), (nodes[1], nodes[2])];
            let (own, internal): (Vec<_>, Vec<_>) = arrows(&mermaid)
                .into_iter()
                .partition(|arrow| steps.contains(arrow));
            assert_eq!(own, steps);
            check_internal(&internal, &nodes, &nodes, with_internal);
            assert_eq!(mermaid, drawing.to_mermaid());
        }
    }
}

/// Each executor has one arrow from the outside, and the outside has no name of another thing.
fn check_internal(internal: &[(&str, &str)], nodes: &[&str], taken: &[&str], is_drawn: bool) {
    if !is_drawn {
        assert_eq!(internal, []);
        return;
    }
    let sources: Vec<_> = internal.iter().map(|arrow| arrow.0).collect();
    let targets: Vec<_> = internal.iter().map(|arrow| arrow.1).collect();
    assert_eq!(sources.len(), nodes.len());
    assert_eq!(unique(&sources).len(), nodes.len());
    assert!(unique(&sources).is_disjoint(&unique(taken)));
    assert_eq!(unique(&targets), unique(nodes));
}

#[test]
fn test_workflow_viz_mermaid_nested_internal_endpoints() {
    for with_other in [false, true] {
        for with_internal in [false, true] {
            let ids: &[&str] = if with_other {
                &["leaf", "internal:leaf"]
            } else {
                &["leaf"]
            };
            let workflow = left_and_right("inner__internal_leaf", &chain(ids));
            let drawing = workflow.drawing();
            let drawing = if with_internal {
                drawing.internal_edges()
            } else {
                drawing
            };
            let mermaid = drawing.to_mermaid();
            let (nodes, boxes) = (nodes(&mermaid), boxes(&mermaid));
            let count = if with_other { 9 } else { 7 };
            assert_eq!((nodes.len(), unique(&nodes).len()), (count, count));
            assert_eq!((boxes.len(), unique(&boxes).len()), (4, 4));
            assert_eq!(nodes[0], "inner__internal_leaf");
            let mut internal = arrows(&mermaid);
            internal.retain(|arrow| !nodes.contains(&arrow.0));
            check_internal(&internal, &nodes, &boxes, with_internal);
            assert_eq!(mermaid, drawing.to_mermaid());
        }
    }
}
