//! The spans of the workflows. The other tests of this file are in the crates with the telemetry.

use agent_framework_telemetry::TelemetryConversation;
use agent_framework_testkit::Recorder;
use agent_framework_workflows::{
    Condition, DataValue, DeliveryStatus, EdgeGroup, EdgeRunner, Executor, Workflow,
    WorkflowBuilder, WorkflowMessage,
};
use futures_util::StreamExt as _;

use crate::helpers::{done, graph, output_executor, silent_executor, text_executor};
use crate::traces::{context, telemetry};

fn small(recorder: &Recorder, name: Option<&str>) -> Workflow {
    let build = WorkflowBuilder::new(text_executor("exec_1"));
    let build = build.telemetry(telemetry(recorder, false));
    let build = match name {
        Some(name) => build.name(name),
        None => build,
    };
    build.build().unwrap()
}

#[tokio::test]
async fn test_workflow_tracer_disabled() {
    let recorder = Recorder::start();
    let off = recorder.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let build = WorkflowBuilder::new(text_executor("one")).telemetry(off.unwrap());
    done(build.build().unwrap().run("test".to_owned())).await;
    assert!(recorder.spans().is_empty());
}

#[test]
fn test_create_workflow_span() {
    let recorder = Recorder::start();
    small(&recorder, Some("test_workflow"));
    let [span] = &recorder.spans()[..] else {
        panic!("one span")
    };
    assert_eq!(span.name, "workflow.build");
    let name = span.get("workflow_builder.name");
    assert_eq!(name.as_deref(), Some("test_workflow"));
    assert!(span.is_closed);
}

/// Work of the reader between two events, and after it left, does not belong to the run.
#[tokio::test]
async fn test_start_workflow_span_does_not_attach_as_current() {
    let recorder = Recorder::start();
    let build = WorkflowBuilder::new(output_executor("one"));
    let build = build.telemetry(telemetry(&recorder, false));
    let mut stream = build.build().unwrap().run("test".to_owned()).stream();
    assert!(stream.next().await.unwrap().is_ok());
    assert!(!recorder.span("invoke_workflow").is_closed);
    assert!(tracing::Span::current().is_none());
    tracing::info_span!("work of the reader").in_scope(|| {});
    assert!(recorder.span("work of the reader").is_first());
    drop(stream);
    assert!(recorder.span("invoke_workflow").is_closed);
}

#[tokio::test]
async fn test_workflow_span_uses_scoped_conversation_id() {
    for name in [None, Some(""), Some("customer_support_pipeline")] {
        for conversation in [Some("application-thread"), Some("explicit-thread"), None] {
            let recorder = Recorder::start();
            let mut run = small(&recorder, name).run("test".to_owned());
            if let Some(conversation) = conversation {
                run = run.value(TelemetryConversation::new(conversation));
            }
            done(run).await;
            let span = recorder.span("invoke_workflow");
            let wanted = name.filter(|name| !name.is_empty());
            let wanted = wanted.map(|name| format!("invoke_workflow {name}"));
            assert_eq!(span.name, wanted.unwrap_or("invoke_workflow".to_owned()));
            let told = span.get("gen_ai.conversation.id");
            assert_eq!(told.as_deref(), conversation);
            // Only the run itself has an operation and a conversation.
            let send = recorder.span("message.send");
            assert_eq!(send.get("gen_ai.conversation.id"), None);
            assert_eq!(send.get("gen_ai.operation.name"), None);
        }
    }
}

#[tokio::test]
async fn test_create_processing_span() {
    let recorder = Recorder::start();
    let executor = Executor::builder("exec_1").kind("TestExecutor");
    let executor = executor
        .on(|_: String, _: agent_framework_workflows::Context| async { Ok(()) })
        .build()
        .unwrap();
    let context = context(&recorder);
    let data = "test".to_owned();
    crate::helpers::execute(&executor, data, &context)
        .await
        .unwrap();
    let span = recorder.span("executor.process");
    assert_eq!(span.name, "executor.process exec_1");
    assert_eq!(span.get("executor.id").as_deref(), Some("exec_1"));
    assert_eq!(span.get("executor.type").as_deref(), Some("TestExecutor"));
}

/// Sends a message over the edge from `source_1` to `target_1`.
async fn over_edge(
    recorder: &Recorder,
    condition: Option<Condition>,
    change: impl Fn(&mut WorkflowMessage),
) {
    let (source, target) = (silent_executor("source_1"), silent_executor("target_1"));
    let group = EdgeGroup::single("source_1", "target_1", condition).unwrap();
    let graph = graph("source_1", &[&source, &target], Vec::new());
    let runner = EdgeRunner::new(group, &graph).unwrap();
    let message = WorkflowMessage::new(DataValue::new("test".to_owned()), "source_1");
    let mut message = message.to("target_1");
    change(&mut message);
    runner.deliver(message, &context(recorder)).await.unwrap();
}

#[tokio::test]
async fn test_create_edge_group_processing_span() {
    let recorder = Recorder::start();
    let condition = Condition::new("always", |_: &String| true);
    over_edge(&recorder, Some(condition), |_| {}).await;
    let span = recorder.span("edge_group.process");
    assert_eq!(span.name, "edge_group.process SingleEdgeGroup");
    let kind = span.get("edge_group.type");
    assert_eq!(kind.as_deref(), Some("SingleEdgeGroup"));
    let id = span.get("edge_group.id").unwrap();
    assert!(id.starts_with("SingleEdgeGroup/"));
    let ends = ["message.source_id", "message.target_id"].map(|name| span.get(name).unwrap());
    assert_eq!(ends, ["source_1", "target_1"]);
}

#[tokio::test]
async fn test_create_edge_group_processing_span_invalid_link() {
    let recorder = Recorder::start();
    over_edge(&recorder, None, |message| {
        let traceparent = "invalid-format".to_owned();
        let wrong = agent_framework_core::telemetry::TraceContext { traceparent };
        message.trace_contexts = vec![wrong];
    })
    .await;
    assert_eq!(recorder.span("edge_group.process").links, []);
    assert_eq!(recorder.span("executor.process").links, []);
}

#[test]
fn test_edge_group_delivery_status_str_and_repr() {
    assert_eq!(DeliveryStatus::Delivered.to_string(), "delivered");
    assert_eq!(DeliveryStatus::Delivered.as_str(), "delivered");
    assert_eq!(DeliveryStatus::Exception.to_string(), "exception");
}
