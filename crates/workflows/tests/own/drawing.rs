//! Drawings: what the tests of Microsoft do not cover.

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};

fn silent(id: &str) -> Executor {
    Executor::function(id, |_: String, _: Context<String>| async { Ok(()) }).unwrap()
}

fn two(first: &str, second: &str) -> Workflow {
    let first = silent(first);
    let build = WorkflowBuilder::new(&first).edge(&first, silent(second));
    build.build().unwrap()
}

fn wrap(id: &str, inner: &Workflow) -> Workflow {
    let inner = SubWorkflow::new(id, inner).build().unwrap();
    WorkflowBuilder::new(inner).build().unwrap()
}

/// The word `end` closes a box in Mermaid, so it cannot be the name of a node.
#[test]
fn a_word_of_the_language_is_not_the_name_of_a_node() {
    let mermaid = two("start", "end").drawing().to_mermaid();
    assert!(mermaid.contains("end_[\"end\"];"), "{mermaid}");
    assert!(mermaid.contains("start --> end_;"), "{mermaid}");
}

/// An id cannot close its quotes and write into the drawing.
#[test]
fn an_id_cannot_write_into_the_drawing() {
    let id = "a\"]; b[\"x\\\n";
    let workflow = two("start", id);
    let mermaid = workflow.drawing().to_mermaid();
    assert!(
        mermaid.contains("[\"a&quot;]; b[&quot;x\\<br/>\"];"),
        "{mermaid}"
    );
    let dot = workflow.drawing().to_dot();
    let quoted = r#""a\"]; b[\"x\\\n""#;
    assert!(
        dot.contains(&format!("{quoted} [label={quoted}];")),
        "{dot}"
    );
}

/// The same workflow at two places has different nodes, at any depth, also when an id has the sign that parts the path.
#[test]
fn nodes_of_equal_workflows_are_different_in_graphviz() {
    let leaf = two("one", "two");
    let sides = ["left", "right"].map(|id| {
        let inner = wrap("inner", &leaf);
        SubWorkflow::new(id, &inner).build().unwrap()
    });
    let start = silent("left/inner");
    let build = WorkflowBuilder::new(&start).fan_out(&start, &sides);
    let dot = build.build().unwrap().drawing().to_dot();
    let mut nodes: Vec<&str> = dot
        .lines()
        .filter(|line| line.contains("label=\"") && line.trim().starts_with('"'))
        .map(|line| line.split(" [").next().unwrap().trim())
        .collect();
    assert_eq!(nodes.len(), 9);
    nodes.sort_unstable();
    nodes.dedup();
    assert_eq!(nodes.len(), 9);
    let mut boxes: Vec<_> = dot
        .lines()
        .filter(|line| line.contains("subgraph"))
        .collect();
    boxes.sort_unstable();
    boxes.dedup();
    assert_eq!(boxes.len(), 4);
}

/// Many ids that look the same for Mermaid take no more time than different ones.
#[test]
fn many_equal_names_are_fast() {
    let ids: Vec<String> = (0..3_000)
        .map(|number: u32| {
            let number = number.to_string();
            let digits = number.chars().map(|digit| {
                let digit = digit.to_digit(10).unwrap();
                char::from_u32(0x4e00 + digit).unwrap()
            });
            let digits: String = digits.collect();
            format!("{digits:零>4}")
        })
        .collect();
    let executors: Vec<Executor> = ids.iter().map(|id| silent(id)).collect();
    let build = WorkflowBuilder::new(&executors[0]).chain(&executors);
    let workflow = build.build().unwrap();
    let start = std::time::Instant::now();
    let mermaid = workflow.drawing().to_mermaid();
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(mermaid.lines().count(), 1 + 3_000 + 2_999);
}

#[test]
fn a_label_needs_an_edge() {
    let build = WorkflowBuilder::new(silent("start")).label("nothing");
    assert_eq!(build.build().unwrap_err().kind(), ErrorKind::InvalidValue);
}
