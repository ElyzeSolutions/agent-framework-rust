//! The spans of a workflow in a store of `OpenTelemetry`: here the links have real numbers.

use agent_framework_testkit as _;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, WorkflowBuilder,
    WorkflowMessage,
};
use opentelemetry::trace::SpanId;

use super::*;

fn forward(id: &str) -> Executor {
    let handler = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

fn join(id: &str) -> Executor {
    let handler = |texts: Vec<String>, ctx: Context<(), String>| async move {
        ctx.output(texts.join(" "));
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

fn find<'a>(spans: &'a [SpanData], name: &str) -> Vec<&'a SpanData> {
    spans.iter().filter(|span| span.name == name).collect()
}

fn id(span: &SpanData) -> SpanId {
    span.span_context.span_id()
}

#[tokio::test]
async fn the_spans_of_a_workflow_have_links_events_and_kinds() {
    let store = Store::new(Sampler::AlwaysOn, false);
    let [start, one, two] = ["start", "one", "two"].map(forward);
    let last = join("last");
    let build = WorkflowBuilder::new(&start)
        .name("diamond")
        .fan_out(&start, [&one, &two])
        .fan_in([&one, &two], &last);
    let workflow = build.telemetry(store.telemetry.clone()).build().unwrap();
    workflow.run("text".to_owned()).await.unwrap();

    let spans = store.spans();
    let [run] = find(&spans, "invoke_workflow diamond")[..] else {
        panic!("one run")
    };
    let events: Vec<&str> = run.events.iter().map(|event| &*event.name).collect();
    assert_eq!(events, ["workflow.started", "workflow.completed"]);
    assert_eq!(run.status, Status::Unset);
    let [last] = find(&spans, "executor.process last")[..] else {
        panic!("one last executor")
    };
    assert_eq!(last.parent_span_id, id(run));
    let links: Vec<SpanId> = last
        .links
        .iter()
        .map(|link| link.span_context.span_id())
        .collect();
    let mut senders = Vec::new();
    for name in ["executor.process one", "executor.process two"] {
        let [executor] = find(&spans, name)[..] else {
            panic!("one {name}")
        };
        let sent = find(&spans, "message.send").into_iter();
        senders.extend(sent.filter(|sent| sent.parent_span_id == id(executor)));
    }
    assert!(
        senders
            .iter()
            .all(|sent| sent.span_kind == SpanKind::Producer)
    );
    let senders: Vec<SpanId> = senders.into_iter().map(id).collect();
    assert_eq!(links, senders);
    // All of it is one trace.
    let trace = run.span_context.trace_id();
    let in_run = |span: &&SpanData| span.name != "workflow.build";
    assert!(
        spans
            .iter()
            .filter(in_run)
            .all(|span| span.span_context.trace_id() == trace)
    );
}

/// The second process has a new trace, and its span points into the first one.
#[tokio::test]
async fn a_checkpoint_links_two_processes() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = |store: &Store| {
        let (one, two) = (forward("one"), forward("two"));
        let build = WorkflowBuilder::new(&one).name("saved").edge(&one, &two);
        let build = build.telemetry(store.telemetry.clone());
        build.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage))
    };
    let sender = {
        let store = Store::new(Sampler::AlwaysOn, false);
        let workflow = build(&store).build().unwrap();
        workflow.run("text".to_owned()).await.unwrap();
        let spans = store.spans();
        let [executor] = find(&spans, "executor.process one")[..] else {
            panic!("one executor")
        };
        let sent = find(&spans, "message.send").into_iter();
        let mut sent = sent.filter(|sent| sent.parent_span_id == id(executor));
        sent.next().unwrap().span_context.clone()
    };
    let checkpoints = storage.list("saved").await.unwrap();
    let mut waiting = checkpoints
        .into_iter()
        .filter(|one| one.messages.contains_key("one"));
    let checkpoint = waiting.next().unwrap().checkpoint_id;

    let store = Store::new(Sampler::AlwaysOn, false);
    let workflow = build(&store).build().unwrap();
    let run = workflow.resume().checkpoint(checkpoint);
    run.await.unwrap();
    let spans = store.spans();
    let [executor] = find(&spans, "executor.process two")[..] else {
        panic!("one executor")
    };
    let [link] = &executor.links.links[..] else {
        panic!("one link")
    };
    assert_eq!(link.span_context.span_id(), sender.span_id());
    assert_eq!(link.span_context.trace_id(), sender.trace_id());
    assert_ne!(executor.span_context.trace_id(), sender.trace_id());
}

/// When nobody keeps the spans, a message carries nothing.
#[tokio::test]
async fn a_dropped_trace_leaves_no_mark_on_the_messages() {
    let store = Store::new(Sampler::AlwaysOff, false);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let (one, two) = (forward("one"), forward("two"));
    let build = WorkflowBuilder::new(&one).name("saved").edge(&one, &two);
    let build = build.telemetry(store.telemetry.clone());
    let build = build.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    build.build().unwrap().run("text".to_owned()).await.unwrap();
    let checkpoints = storage.list("saved").await.unwrap();
    let messages: Vec<&WorkflowMessage> = checkpoints
        .iter()
        .flat_map(|one| one.messages.values().flatten())
        .collect();
    assert!(!messages.is_empty());
    assert!(messages.iter().all(|one| one.trace_contexts.is_empty()));
    assert_eq!(store.spans().len(), 0);
}
