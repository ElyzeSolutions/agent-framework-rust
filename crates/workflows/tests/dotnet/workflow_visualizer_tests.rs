//! .NET: `WorkflowVisualizerTests.cs`.

use agent_framework_workflows::{
    Condition, Context, Executor, SubWorkflow, Workflow, WorkflowBuilder,
};

fn executor(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

fn join(id: &str) -> Executor {
    let handler = |texts: Vec<String>, ctx: Context<String>| async move {
        ctx.send(texts.join(","));
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part} in {text}");
    }
}

/// Two executors with this text at the edge.
fn labeled(label: &str) -> String {
    let start = executor("start");
    let build = WorkflowBuilder::new(&start).edge(&start, executor("finish"));
    let workflow = build.label(label).build().unwrap();
    workflow.drawing().to_mermaid()
}

/// A condition, a fan-out and a fan-in.
fn mixed() -> Workflow {
    let [start, a, b, c] = ["start", "a", "b", "c"].map(executor);
    let is_test = Condition::new("is_test", |text: &String| text.contains("test"));
    let build = WorkflowBuilder::new(&start)
        .edge_when(&start, &a, is_test)
        .fan_out(&a, [&b, &c])
        .fan_in([&b, &c], join("end"));
    build.build().unwrap()
}

#[test]
fn to_dot_string_namespaces_nodes_in_nested_workflow() {
    let start = executor("start");
    let inner = WorkflowBuilder::new(&start).edge(&start, executor("finish"));
    let nested = SubWorkflow::new("nested", &inner.build().unwrap());
    let build = WorkflowBuilder::new(&start).edge(&start, nested.build().unwrap());
    let dot = build.build().unwrap().drawing().to_dot();
    let parts = [
        "subgraph cluster_",
        "label=\"sub-workflow: nested\";",
        "\"start\" -> \"nested\";",
        "\"nested/start\" -> \"nested/finish\";",
    ];
    has(&dot, &parts);
    assert!(!dot.contains("\"start\" -> \"finish\";"));
}

#[test]
fn test_workflow_viz_fan_out_edges() {
    let start = executor("start");
    let targets = ["target1", "target2", "target3"].map(executor);
    let build = WorkflowBuilder::new(&start).fan_out(&start, &targets);
    let dot = build.build().unwrap().drawing().to_dot();
    let parts = [
        "\"start\" -> \"target1\"",
        "\"start\" -> \"target2\"",
        "\"start\" -> \"target3\"",
    ];
    has(&dot, &parts);
}

#[test]
fn test_workflow_viz_mixed_edge_types() {
    let parts = [
        "\"start\" -> \"a\" [style=dashed, label=\"conditional\"];",
        "\"a\" -> \"b\"",
        "\"a\" -> \"c\"",
        "shape=ellipse",
        "label=\"fan-in\"",
    ];
    has(&mixed().drawing().to_dot(), &parts);
}

#[test]
fn test_workflow_viz_single_node_workflow() {
    let workflow = WorkflowBuilder::new(executor("single")).build().unwrap();
    let dot = workflow.drawing().to_dot();
    has(&dot, &["\"single\"", "fillcolor=lightgreen", "(Start)"]);
}

#[test]
fn test_workflow_viz_self_loop_edge() {
    let node = executor("loop");
    let is_short = Condition::new("is_short", |text: &String| text.len() < 10);
    let build = WorkflowBuilder::new(&node).edge_when(&node, &node, is_short);
    let dot = build.build().unwrap().drawing().to_dot();
    let edge = "\"loop\" -> \"loop\" [style=dashed, label=\"conditional\"];";
    has(&dot, &[edge]);
}

/// `end` is a word of Mermaid, so the node has another name. .NET writes a drawing here that Mermaid cannot read.
#[test]
fn test_workflow_viz_mermaid_complex_workflow() {
    let [start, one, two, end] = ["start", "middle1", "middle2", "end"].map(executor);
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &one)
        .edge(&start, &two)
        .edge(&one, &end)
        .edge(&two, &end);
    let mermaid = build.build().unwrap().drawing().to_mermaid();
    let parts = [
        "start[\"start (Start)\"]",
        "\"middle1\"",
        "\"middle2\"",
        "\"end\"",
        "start --> middle1;",
        "start --> middle2;",
        "middle1 --> end_;",
        "middle2 --> end_;",
    ];
    has(&mermaid, &parts);
}

#[test]
fn test_workflow_viz_mermaid_mixed_edge_types() {
    let mermaid = mixed().drawing().to_mermaid();
    let parts = [
        "-. conditional .->",
        "((fan-in))",
        "\"start (Start)\"",
        "\"a\"",
        "\"b\"",
        "\"c\"",
        "\"end\"",
    ];
    has(&mermaid, &parts);
    assert!(!mermaid.contains(".-->"));
}

#[test]
fn test_workflow_viz_mermaid_edge_label_with_pipe() {
    let mermaid = labeled("High | Low Priority");
    has(&mermaid, &["-->|High &#124; Low Priority|"]);
}

#[test]
fn test_workflow_viz_mermaid_edge_label_with_special_chars() {
    let mermaid = labeled("Score >= 90 & < 100");
    has(&mermaid, &["|Score &gt;= 90 &amp; &lt; 100|"]);
}

#[test]
fn test_workflow_viz_mermaid_edge_label_with_newline() {
    let mermaid = labeled("Line 1\nLine 2");
    has(&mermaid, &["|Line 1<br/>Line 2|"]);
}
