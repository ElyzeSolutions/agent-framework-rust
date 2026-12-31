use std::sync::Arc;

use agent_framework_core::telemetry::{Telemetry, TraceContext};
use agent_framework_core::types::Error;
use agent_framework_telemetry::TelemetryConversation;
use agent_framework_testkit::{Recorder, SpanRecord};
use agent_framework_workflows::{
    CheckpointStorage as _, Context, DataValue, EdgeGroup, EdgeRunner, ErrorDetails, Executor,
    FunctionWorkflow, InMemoryCheckpointStorage, RunContext, RunnerContext, Step, WorkflowBuilder,
    WorkflowEvent, WorkflowMessage,
};
use futures_util::StreamExt as _;
use tracing::Instrument as _;

use crate::helpers::{execute, read, shared, soon, text_aggregator};
use crate::traces::{
    SECRET, assert_failed, context, event_value, events, foreign, sent_by, telemetry,
};

fn worker(id: &str, prefix: &'static str) -> Executor {
    let build = Executor::builder(id).kind("MockExecutor");
    build
        .on(move |text: String, ctx: Context<String>| async move {
            ctx.send(format!("{prefix}: {text}"));
            Ok(())
        })
        .build()
        .unwrap()
}

fn failing() -> Executor {
    let handler = |_: String, _: Context| async { Err(format!("Test error: {SECRET}").into()) };
    Executor::function("failing_executor", handler).unwrap()
}

/// Runs to the end, with or without a reader of the events.
macro_rules! finish {
    ($run:expr, $streaming:expr) => {
        if $streaming {
            let (_, error) = soon(read($run.stream())).await;
            assert!(error.is_none(), "{error:?}");
        } else {
            soon($run.into_future()).await.unwrap();
        }
    };
}

/// The only run, with its start on it.
fn run_span(recorder: &Recorder) -> SpanRecord {
    let span = recorder.span("invoke_workflow");
    assert_eq!(events(recorder, &span)[0], "workflow.started");
    span
}

#[tokio::test]
async fn test_workflow_run_span_uses_semantic_convention_name() {
    let given = "WorkflowBuilder-00000000-0000-0000-0000-000000000000";
    let names = [
        Some("customer_support_pipeline"),
        None,
        Some(""),
        Some(given),
    ];
    for streaming in [false, true] {
        for name in names {
            let recorder = Recorder::start();
            let mut build = WorkflowBuilder::new(worker("mock_executor", "processed"));
            if let Some(name) = name {
                build = build.name(name);
            }
            let workflow = build
                .telemetry(telemetry(&recorder, false))
                .build()
                .unwrap();
            let run = workflow.run("test input".to_owned());
            finish!(
                run.value(TelemetryConversation::new("workflow-thread")),
                streaming
            );
            assert_run(&recorder, name.filter(|name| !name.is_empty()));
        }
        // A function always has a name of the program.
        let recorder = Recorder::start();
        let echo = |text: String, _: RunContext| async move { Ok(text) };
        let build = FunctionWorkflow::builder("customer_support_pipeline", echo);
        let workflow = build.telemetry(telemetry(&recorder, false)).build();
        let run = workflow.run("test input".to_owned());
        finish!(
            run.value(TelemetryConversation::new("workflow-thread")),
            streaming
        );
        assert_run(&recorder, names[0]);
    }
}

#[track_caller]
fn assert_run(recorder: &Recorder, name: Option<&str>) {
    let span = run_span(recorder);
    let wanted = name.map_or("invoke_workflow".to_owned(), |name| {
        format!("invoke_workflow {name}")
    });
    assert_eq!(span.name, wanted);
    assert_eq!(span.get("workflow.name"), None);
    assert_eq!(span.get("gen_ai.workflow.name").as_deref(), name);
    let operation = span.get("gen_ai.operation.name");
    assert_eq!(operation.as_deref(), Some("invoke_workflow"));
    let conversation = span.get("gen_ai.conversation.id");
    assert_eq!(conversation.as_deref(), Some("workflow-thread"));
}

#[tokio::test]
async fn test_unnamed_workflow_preserves_runtime_name_and_checkpoint_identity() {
    for streaming in [false, true] {
        let recorder = Recorder::start();
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let build = || {
            let build = WorkflowBuilder::new(worker("mock_executor", "processed"));
            build.telemetry(telemetry(&recorder, false))
        };
        let workflow = build().checkpoints(shared(&storage)).build().unwrap();
        let name = workflow.name().to_owned();
        assert!(name.starts_with("WorkflowBuilder-"));
        assert_ne!(build().build().unwrap().name(), name);

        finish!(workflow.run("test input".to_owned()), streaming);
        assert_eq!(workflow.name(), name);
        assert_eq!(workflow.to_json()["name"], name.as_str());
        let checkpoints = storage.list(&name).await.unwrap();
        assert!(!checkpoints.is_empty());
        assert!(checkpoints.iter().all(|one| one.workflow_name == name));
        let span = run_span(&recorder);
        assert_eq!(span.name, "invoke_workflow");
        assert_eq!(span.get("gen_ai.workflow.name"), None);
    }
}

#[tokio::test]
async fn test_span_creation_and_attributes() {
    let recorder = Recorder::start();
    let sender = Executor::builder("executor-456").kind("TestExecutor");
    let sender = sender
        .on(|text: String, ctx: Context<String>| async move {
            ctx.send_to("target-789", text);
            Ok(())
        })
        .build()
        .unwrap();
    let target = Executor::function("target-789", |_: String, _: Context| async { Ok(()) });
    let build = WorkflowBuilder::new(&sender).edge(&sender, target.unwrap());
    let workflow = build
        .telemetry(telemetry(&recorder, false))
        .build()
        .unwrap();
    finish!(workflow.run("test".to_owned()), false);

    let run = run_span(&recorder);
    assert_eq!(run.get("otel.kind").as_deref(), Some("internal"));
    assert_eq!(run.get("workflow.id").as_deref(), Some(workflow.id()));
    assert_eq!(
        events(&recorder, &run),
        ["workflow.started", "workflow.completed"]
    );

    let process = recorder.span("executor.process executor-456");
    assert!(process.is_in(&run));
    for (name, value) in [
        ("otel.kind", "internal"),
        ("executor.id", "executor-456"),
        ("executor.type", "TestExecutor"),
        ("message.type", "standard"),
        ("message.payload_type", "string"),
    ] {
        assert_eq!(process.get(name).as_deref(), Some(value), "{name}");
    }

    let send = recorder.span("message.send");
    assert!(send.is_in(&process));
    for (name, value) in [
        ("otel.kind", "producer"),
        ("message.type", "string"),
        ("message.destination_executor_id", "target-789"),
    ] {
        assert_eq!(send.get(name).as_deref(), Some(value), "{name}");
    }
    for span in [process, send] {
        assert_eq!(span.get("gen_ai.operation.name"), None);
    }
}

#[tokio::test]
async fn test_trace_context_handling() {
    let recorder = Recorder::start();
    let executor = worker("test-executor", "processed");
    let context = context(&recorder);
    let origin = foreign(0x1234_5678_9012_3456);

    let group = EdgeGroup::single("source", executor.id(), None);
    let graph = crate::helpers::graph(executor.id(), &[&executor], Vec::new());
    let runner = EdgeRunner::new(group.unwrap(), &graph).unwrap();
    let message = WorkflowMessage::new(DataValue::new("test message".to_owned()), "source");
    let message = sent_by(message, &[0x1234_5678_9012_3456]);
    runner.deliver(message, &context).await.unwrap();

    let process = recorder.span("executor.process test-executor");
    assert_eq!(process.get("executor.id").as_deref(), Some("test-executor"));
    assert_eq!(
        process.get("executor.type").as_deref(),
        Some("MockExecutor")
    );
    assert_eq!(process.get("message.type").as_deref(), Some("standard"));
    let payload = process.get("message.payload_type");
    assert_eq!(payload.as_deref(), Some("string"));
    assert_eq!(process.links, [origin]);

    // The message that the executor sent has the place of its own span.
    let send = recorder.span("message.send");
    let [message] = &context.take_messages()[..] else {
        panic!("one message")
    };
    assert_eq!(message.trace_contexts, [send.trace_context()]);
}

#[tokio::test]
async fn test_trace_context_disabled_when_tracing_disabled() {
    let recorder = Recorder::start();
    let off = recorder.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let context = RunnerContext::new().value(off.unwrap());
    let executor = worker("test-executor", "processed");
    let data = "test message".to_owned();
    execute(&executor, data, &context).await.unwrap();
    let [message] = &context.take_messages()[..] else {
        panic!("one message")
    };
    assert_eq!(message.trace_contexts, []);
    assert!(recorder.spans().is_empty());
}

#[tokio::test]
async fn test_end_to_end_workflow_tracing() {
    let recorder = Recorder::start();
    let one = worker("executor1", "processed");
    let (two, three) = (worker("executor2", "second"), worker("executor3", "third"));
    let aggregator = text_aggregator("aggregator");
    let build = WorkflowBuilder::new(&one)
        .fan_out(&one, [&two, &three])
        .fan_in([&two, &three], &aggregator)
        .telemetry(telemetry(&recorder, false));
    let workflow = build.build().unwrap();

    let build = recorder.span("workflow.build");
    assert_eq!(build.get("workflow.id").as_deref(), Some(workflow.id()));
    let definition = build.json("workflow.definition");
    assert_eq!(definition, Some(workflow.to_json()));
    let told = [
        "build.started",
        "build.validation_completed",
        "build.completed",
    ];
    assert_eq!(events(&recorder, &build), told);

    recorder.clear();
    let named = WorkflowBuilder::new(worker("start", "processed"))
        .name("Test Pipeline")
        .description("Test workflow description");
    let named = named.telemetry(telemetry(&recorder, false));
    named.build().unwrap();
    let build = recorder.span("workflow.build");
    let name = build.get("workflow_builder.name");
    assert_eq!(name.as_deref(), Some("Test Pipeline"));
    let description = build.get("workflow_builder.description");
    assert_eq!(description.as_deref(), Some("Test workflow description"));

    recorder.clear();
    let outer = tracing::info_span!("outer");
    let mut stream = workflow.run("test input".to_owned()).stream();
    async {
        while let Some(event) = stream.next().await {
            // The span of the run is not active for the reader.
            assert_eq!(tracing::Span::current().id(), outer.id());
            event.unwrap();
        }
    }
    .instrument(outer.clone())
    .await;
    drop((stream, outer));
    assert_links(&recorder);
}

/// Each executor is in the run, and the last one points to both of its senders.
fn assert_links(recorder: &Recorder) {
    let run = run_span(recorder);
    assert!(run.is_in(&recorder.span("outer")));
    assert_eq!(
        events(recorder, &run),
        ["workflow.started", "workflow.completed"]
    );
    let spans = recorder.spans();
    let named = |start: &str| {
        let named = spans.iter().filter(|span| span.name.starts_with(start));
        named.collect::<Vec<_>>()
    };
    let work = named("executor.process");
    assert_eq!(work.len(), 4);
    assert!(work.iter().all(|span| span.is_in(&run)));
    assert!(spans.iter().all(|span| span.is_closed));
    assert!(named("workflow.build").is_empty());
    let sent = named("message.send");
    let last = recorder.span("executor.process aggregator");
    for id in ["executor2", "executor3"] {
        let sender = recorder.span(&format!("executor.process {id}"));
        let sent: Vec<_> = sent.iter().filter(|span| span.is_in(&sender)).collect();
        assert_eq!(sent.len(), 1);
        assert!(last.is_linked_to(sent[0]));
    }
    assert_eq!(last.links.len(), 2);
}

#[track_caller]
fn assert_details(details: &ErrorDetails, sensitive: bool) {
    assert!(!details.error_type.contains(SECRET));
    if sensitive {
        assert!(details.message.contains(SECRET));
        assert!(details.traceback.as_ref().unwrap().contains(SECRET));
    } else {
        assert_eq!(details.message, details.error_type);
        assert_eq!(details.traceback, None);
    }
}

/// The run and one executor of it failed.
#[track_caller]
fn assert_failures(events: &[WorkflowEvent], sensitive: bool) {
    let details = |event: &WorkflowEvent| match event {
        WorkflowEvent::Failed { details } => Some((true, details.clone())),
        WorkflowEvent::ExecutorFailed { details, .. } => Some((false, details.clone())),
        _ => None,
    };
    let mut found: Vec<_> = events.iter().filter_map(details).collect();
    found.sort_by_key(|(is_run, _)| *is_run);
    let [(false, executor), (true, run)] = &found[..] else {
        panic!("two failures: {found:?}")
    };
    assert_details(executor, sensitive);
    assert_details(run, sensitive);
}

#[track_caller]
fn assert_failed_run(recorder: &Recorder, sensitive: bool) {
    let run = run_span(recorder);
    assert_eq!(
        events(recorder, &run),
        ["workflow.started", "workflow.error"]
    );
    assert_failed(recorder, &run, "Other", sensitive);
    let kind = event_value(recorder, "workflow.error", "error.type");
    assert_eq!(kind.as_deref(), Some("Other"));
    let text = event_value(recorder, "workflow.error", "error.message");
    assert_eq!(text.is_some_and(|text| text.contains(SECRET)), sensitive);
    assert_eq!(recorder.everything().contains(SECRET), sensitive);
}

#[tokio::test]
async fn test_workflow_error_handling_in_tracing() {
    for sensitive in [true, false] {
        let recorder = Recorder::start();
        let build = WorkflowBuilder::new(failing());
        let build = build.telemetry(telemetry(&recorder, sensitive));
        let workflow = build.build().unwrap();
        let stream = workflow.run("test input".to_owned()).stream();
        let (events, error) = soon(read(stream)).await;
        assert!(error.unwrap().to_string().contains("Test error"));
        assert_failures(&events, sensitive);
        assert_failed_run(&recorder, sensitive);
        let executor = recorder.span("executor.process failing_executor");
        assert_failed(&recorder, &executor, "Other", sensitive);
    }
}

#[tokio::test]
async fn test_functional_workflow_error_respects_sensitive_data() {
    for sensitive in [true, false] {
        let recorder = Recorder::start();
        let step = Step::new("failing_step", |text: String, _| async move {
            Err::<(), _>(format!("Functional workflow failed: {text}").into())
        });
        let function = move |text: String, run: RunContext| {
            let step = step.clone();
            async move { run.step(&step, text).await }
        };
        let build = FunctionWorkflow::builder("failing_workflow", function);
        let workflow = build.telemetry(telemetry(&recorder, sensitive)).build();
        let stream = workflow.run(SECRET.to_owned()).stream();
        let (events, error) = soon(read(stream)).await;
        let text = error.unwrap().to_string();
        assert!(text.contains("Functional workflow failed"));
        assert_failures(&events, sensitive);
        assert_failed_run(&recorder, sensitive);
        let run = run_span(&recorder);
        assert_eq!(run.name, "invoke_workflow failing_workflow");
    }
}

/// Python stops a run with an exception. In Rust the reader or the caller drops it.
#[tokio::test]
async fn test_workflow_span_lifecycle_exceptions_are_not_failures() {
    let endless = |_: String, ctx: Context<(), String>| async move {
        ctx.output("ready".to_owned());
        std::future::pending().await
    };
    let executor = Executor::function("endless", endless).unwrap();
    for by_token in [false, true] {
        let recorder = Recorder::start();
        let build = WorkflowBuilder::new(&executor).telemetry(telemetry(&recorder, true));
        let workflow = build.build().unwrap();
        let stop = agent_framework_core::StopToken::new();
        let run = workflow.run("test input".to_owned()).stop(&stop);
        let mut stream = run.stream();
        while let Some(event) = soon(stream.next()).await {
            if matches!(event.unwrap(), WorkflowEvent::Output { .. }) {
                break;
            }
        }
        if by_token {
            stop.stop("The caller stops.");
            let (_, error) = soon(read(stream)).await;
            assert!(error.is_some());
        } else {
            drop(stream);
        }
        for name in ["invoke_workflow", "executor.process endless"] {
            let span = recorder.span(name);
            assert!(span.is_closed, "{name}");
            assert!(!span.is_error(), "{name}");
            assert_eq!(span.get("error.type"), None);
        }
        let lines = recorder.lines();
        assert!(!lines.iter().any(|line| line.message == "exception"));
    }
}

/// The message waits in a checkpoint, and another workflow loads it.
#[tokio::test]
async fn test_message_trace_context_serialization() {
    let recorder = Recorder::start();
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || {
        let (one, two) = (worker("one", "first"), worker("two", "second"));
        let build = WorkflowBuilder::new(&one).name("saved").edge(&one, &two);
        let telemetry: Telemetry = telemetry(&recorder, false);
        let build = build.telemetry(telemetry).checkpoints(shared(&storage));
        build.build().unwrap()
    };
    finish!(build().run("test".to_owned()), false);

    let first = recorder.span("executor.process one");
    let mut spans = recorder.spans().into_iter();
    let sent = spans.find(|span| span.name == "message.send" && span.is_in(&first));
    let place: TraceContext = sent.unwrap().trace_context();
    let checkpoints = storage.list("saved").await.unwrap();
    let is_waiting = |messages: &Vec<WorkflowMessage>| messages[0].source_id == "one";
    let checkpoint = checkpoints
        .into_iter()
        .find(|one| one.messages.values().any(is_waiting));
    let checkpoint = checkpoint.unwrap();
    let json = serde_json::to_value(&checkpoint.messages["one"][0]).unwrap();
    assert_eq!(
        json["trace_contexts"],
        serde_json::json!([{"traceparent": place.traceparent}])
    );
    let restored: WorkflowMessage = serde_json::from_value(json).unwrap();
    assert_eq!(restored.trace_contexts, std::slice::from_ref(&place));

    recorder.clear();
    let other = build();
    let run = other.resume().checkpoint(checkpoint.checkpoint_id);
    finish!(run, false);
    let second = recorder.span("executor.process two");
    assert_eq!(second.links, [place]);
}

#[test]
fn test_workflow_build_error_tracing() {
    for sensitive in [true, false] {
        let recorder = Recorder::start();
        let one = worker("one", "first");
        // The same edge two times is a mistake in the graph.
        let build = WorkflowBuilder::new(&one)
            .chain([&one])
            .telemetry(telemetry(&recorder, sensitive));
        let error: Error = build.build().unwrap_err();
        assert!(error.to_string().contains("At least two executors"));

        let [span] = &recorder.spans()[..] else {
            panic!("one span")
        };
        assert_eq!(span.name, "workflow.build");
        assert!(span.is_error() && span.is_closed);
        assert_eq!(events(&recorder, span), ["build.started", "build.error"]);
        let kind = event_value(&recorder, "build.error", "build.error.type");
        assert_eq!(kind.as_deref(), Some("InvalidValue"));
        assert_eq!(span.get("error.type"), kind);
        let text = event_value(&recorder, "build.error", "build.error.message");
        assert_eq!(text.is_some(), sensitive);
        let status = span.get("otel.status_description").unwrap_or_default();
        assert_eq!(status.contains("At least two executors"), sensitive);
        let lines = recorder.lines();
        let has_text = lines.iter().any(|line| line.message == "exception");
        assert_eq!(has_text, sensitive);
        let everything = recorder.everything();
        assert_eq!(everything.contains("At least two executors"), sensitive);
    }
}
