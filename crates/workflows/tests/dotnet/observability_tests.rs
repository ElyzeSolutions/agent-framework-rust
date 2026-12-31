//! .NET: `ObservabilityTests.cs`. .NET has one span more, `workflow.session`. Here and in Python the run is the outer span.

use std::collections::BTreeMap;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{Environment, Settings};
use agent_framework_telemetry::TelemetryConversation;
use agent_framework_testkit::{Logs, Recorder};
use agent_framework_workflows::{
    Context, DataType, Executor, WorkflowBuilder, WorkflowData, WorkflowSpan,
};
use serde::{Deserialize, Serialize, Serializer};

use super::helpers::{done, show};

/// Writes a text in capital letters.
pub fn uppercase() -> Executor {
    let handler = |text: String, ctx: Context<String>| async move {
        ctx.send(text.to_uppercase());
        Ok(())
    };
    Executor::function("UppercaseExecutor", handler).unwrap()
}

/// Turns a text around.
pub fn reverse() -> Executor {
    let handler = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text.chars().rev().collect::<String>());
        Ok(())
    };
    Executor::function("ReverseTextExecutor", handler).unwrap()
}

/// Both, one after the other.
pub fn both(recorder: &Recorder) -> WorkflowBuilder {
    let (first, last) = (uppercase(), reverse());
    let telemetry = recorder.telemetry(&[]).unwrap();
    let build = WorkflowBuilder::new(&first).edge(&first, &last);
    build.output_from([&last]).telemetry(telemetry)
}

/// How many spans of each kind there are.
fn counts(recorder: &Recorder) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for name in recorder.names() {
        let kind = name.split(' ').next().unwrap().to_owned();
        *counts.entry(kind).or_default() += 1;
    }
    counts
}

/// Runs the workflow and gives the kinds of its spans.
async fn kinds(hidden: WorkflowSpan) -> Vec<String> {
    let recorder = Recorder::start();
    let workflow = both(&recorder).hide_span(hidden).build().unwrap();
    let result = done(workflow.run("Hello".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["OLLEH"]);
    counts(&recorder).into_keys().collect()
}

#[tokio::test]
async fn creates_workflow_end_to_end_activities_with_correct_name_default_async() {
    let recorder = Recorder::start();
    let workflow = both(&recorder).build().unwrap();
    done(workflow.run("Hello, World!".to_owned())).await;
    let wanted = [
        ("workflow.build", 1),
        ("invoke_workflow", 1),
        ("edge_group.process", 2),
        ("executor.process", 2),
        ("message.send", 1),
    ];
    let wanted = wanted.map(|(name, count)| (name.to_owned(), count));
    assert_eq!(counts(&recorder), BTreeMap::from(wanted));
    let run = recorder.span("invoke_workflow");
    let lines = recorder.lines().into_iter();
    let events: Vec<String> = lines
        .filter(|line| line.target == "agent_framework::span" && line.is_in(&run))
        .map(|line| line.message)
        .collect();
    assert_eq!(events, ["workflow.started", "workflow.completed"]);
}

/// The fields that the span of a run has at its start, where a sampler sees them.
async fn at_creation(name: Option<&str>, conversation: Option<&str>) -> String {
    let settings = Settings::new("").with_environment(Environment::empty());
    let telemetry = Telemetry::new(&settings).unwrap();
    let mut build = WorkflowBuilder::new(show("show")).telemetry(telemetry);
    if let Some(name) = name {
        build = build.name(name);
    }
    let mut run = build.build().unwrap().run("hello".to_owned());
    if let Some(conversation) = conversation {
        run = run.value(TelemetryConversation::new(conversation));
    }
    let logs = Logs::start();
    done(run).await;
    let mut spans = logs.spans().into_iter();
    spans
        .find(|span| span.starts_with("invoke_workflow"))
        .unwrap()
}

#[tokio::test]
async fn workflow_run_activity_provides_semantic_conventions_at_creation() {
    for name in [None, Some(""), Some(" "), Some("customer_support_pipeline")] {
        let span = at_creation(name, None).await;
        assert!(span.contains("gen_ai.operation.name"), "{span}");
        let has_name = name.is_some_and(|name| !name.trim().is_empty());
        let wanted = "invoke_workflow customer_support_pipeline";
        assert_eq!(span.contains(wanted), has_name, "{span}");
        assert_eq!(span.contains("otel.name"), has_name, "{span}");
    }
}

#[tokio::test]
async fn workflow_run_activity_uses_conversation_context_at_creation() {
    for conversation in [None, Some(""), Some(" "), Some("otel-thread")] {
        let span = at_creation(Some("customer_support_pipeline"), conversation).await;
        let is_there = conversation == Some("otel-thread");
        assert_eq!(span.contains("gen_ai.conversation.id"), is_there, "{span}");
        assert_eq!(span.contains("otel-thread"), is_there, "{span}");
    }
}

#[tokio::test]
async fn workflow_activities_without_meaningful_name_omit_workflow_name_async() {
    for name in ["", " "] {
        let recorder = Recorder::start();
        let workflow = both(&recorder).name(name).build().unwrap();
        done(workflow.run("Hello, World!".to_owned())).await;
        assert_eq!(recorder.span("invoke_workflow").name, "invoke_workflow");
        for span in recorder.spans() {
            assert_eq!(span.get("gen_ai.workflow.name"), None);
            assert_eq!(span.get("workflow.name"), None);
        }
    }
}

#[tokio::test]
async fn disable_workflow_build_prevents_workflow_build_activity_async() {
    let kinds = kinds(WorkflowSpan::Build).await;
    let wanted = [
        "edge_group.process",
        "executor.process",
        "invoke_workflow",
        "message.send",
    ];
    assert_eq!(kinds, wanted);
}

#[tokio::test]
async fn disable_workflow_run_prevents_workflow_run_activity_async() {
    let kinds = kinds(WorkflowSpan::Run).await;
    let wanted = [
        "edge_group.process",
        "executor.process",
        "message.send",
        "workflow.build",
    ];
    assert_eq!(kinds, wanted);
}

#[tokio::test]
async fn disable_executor_process_prevents_executor_process_activity_async() {
    let kinds = kinds(WorkflowSpan::Executor).await;
    let wanted = [
        "edge_group.process",
        "invoke_workflow",
        "message.send",
        "workflow.build",
    ];
    assert_eq!(kinds, wanted);
}

#[tokio::test]
async fn disable_edge_group_process_prevents_edge_group_process_activity_async() {
    let kinds = kinds(WorkflowSpan::EdgeGroup).await;
    let wanted = [
        "executor.process",
        "invoke_workflow",
        "message.send",
        "workflow.build",
    ];
    assert_eq!(kinds, wanted);
}

#[tokio::test]
async fn disable_message_send_prevents_message_send_activity_async() {
    let kinds = kinds(WorkflowSpan::Message).await;
    let wanted = [
        "edge_group.process",
        "executor.process",
        "invoke_workflow",
        "workflow.build",
    ];
    assert_eq!(kinds, wanted);
}

/// Runs the workflow with a secret, and with the switch for private data. No span may have the secret.
async fn runs_without_data(sensitive: &str) -> agent_framework_testkit::Recording {
    let recorder = Recorder::start();
    let telemetry = recorder.telemetry(&[("ENABLE_SENSITIVE_DATA", sensitive)]);
    let build = both(&recorder).telemetry(telemetry.unwrap());
    let result = done(build.build().unwrap().run("secret".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["TERCES"]);
    let told = recorder.everything();
    for text in ["secret", "SECRET", "TERCES"] {
        assert!(!told.contains(text), "{told}");
    }
    recorder
}

#[tokio::test]
async fn enable_sensitive_data_does_not_log_executor_input_and_output_async() {
    for sensitive in ["false", "true"] {
        let recorder = runs_without_data(sensitive).await;
        let span = recorder.span("executor.process UppercaseExecutor");
        let id = span.get("executor.id");
        assert_eq!(id.as_deref(), Some("UppercaseExecutor"));
        assert!(span.get("executor.type").is_some());
        assert!(span.get("message.type").is_some());
        for span in recorder.spans() {
            assert_eq!(span.get("executor.input"), None);
            assert_eq!(span.get("executor.output"), None);
        }
    }
}

#[tokio::test]
async fn enable_sensitive_data_does_not_log_message_content_async() {
    for sensitive in ["false", "true"] {
        let recorder = runs_without_data(sensitive).await;
        // The sender is the executor around the span.
        let send = recorder.span("message.send");
        assert!(send.is_in(&recorder.span("executor.process UppercaseExecutor")));
        let spans = recorder.spans();
        assert!(spans.iter().all(|one| one.get("message.content").is_none()));
    }
}

/// A message that cannot become JSON.
#[derive(Debug, Clone, Deserialize)]
struct Unserializable;

impl Serialize for Unserializable {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("no JSON form"))
    }
}

impl WorkflowData for Unserializable {
    fn data_type() -> DataType {
        DataType::named("unserializable")
    }
}

#[tokio::test]
async fn enable_sensitive_data_unserializable_message_does_not_fail_workflow_async() {
    let recorder = Recorder::start();
    let sender = |_: String, ctx: Context<Unserializable>| async move {
        ctx.send_to("receiver", Unserializable);
        Ok(())
    };
    let sender = Executor::function("sender", sender).unwrap();
    let receiver = |_: Unserializable, ctx: Context<(), String>| async move {
        ctx.output("done".to_owned());
        Ok(())
    };
    let receiver = Executor::function("receiver", receiver).unwrap();
    let telemetry = recorder.telemetry(&[("ENABLE_SENSITIVE_DATA", "true")]);
    let build = WorkflowBuilder::new(&sender).edge(&sender, &receiver);
    let workflow = build.telemetry(telemetry.unwrap()).build().unwrap();
    let result = done(workflow.run("start".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["done"]);
    let send = recorder.span("message.send");
    let kind = send.get("message.type");
    assert_eq!(kind.as_deref(), Some("unserializable"));
    assert!(
        recorder
            .span("executor.process receiver")
            .is_linked_to(&send)
    );
}
