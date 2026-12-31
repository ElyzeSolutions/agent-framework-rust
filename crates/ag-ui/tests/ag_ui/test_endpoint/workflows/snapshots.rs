//! The stored conversation of a workflow.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_ag_ui::{AgUiWorkflow, MemorySnapshots};
use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_workflows::{DataValue, ExecutorBuilder, HandlerResult};

use super::{choose, reported};
use crate::support::workflow::{Dict, Open, dict, flight_choice, flights, say, show, starts};
use crate::support::*;

/// Counts the runs of an executor.
#[derive(Clone, Default)]
struct Count(Arc<AtomicUsize>);

impl Count {
    fn now(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    /// An executor that gets the number of its run.
    fn starts(
        &self,
        id: &str,
        act: impl Fn(usize, &Open) -> HandlerResult + Send + Sync + 'static,
    ) -> ExecutorBuilder {
        let count = Self::clone(self);
        starts(id, move |ctx| {
            let done = act(count.0.fetch_add(1, Ordering::SeqCst) + 1, &ctx);
            async { done }
        })
    }
}

/// A thread `workflow-thread` in `tenant-a` whose conversation is stored.
fn stored(executor: ExecutorBuilder) -> Talk {
    let source = show(executor).snapshots(MemorySnapshots::new());
    Talk::scoped(source, "workflow-thread")
}

/// An event of the program, as the output of an executor.
fn event_value(json: &Value) -> DataValue {
    DataValue::new(event(json))
}

fn asks_approval(ctx: &Open) {
    let question = json!({"message": "Approve workflow step", "options": ["Approve", "Reject"]});
    ctx.ask_with_id::<_, Dict>("workflow-approval", dict(&question));
}

fn contents(messages: &Value) -> Value {
    each(messages, "content")
}

#[tokio::test]
async fn test_endpoint_workflow_omitted_thread_snapshot_hydrates_by_reported_thread_id() {
    let store = Arc::new(MemorySnapshots::new());
    let source =
        AgUiWorkflow::new(flights()).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let endpoint = open_to(source, "tenant-a").build().unwrap();
    let thread = reported(&ask_endpoint(&endpoint, &user("Book me a flight")).await);
    let found = kept(&*store, "tenant-a", thread.as_str().unwrap()).await;
    assert!(found.is_object());
    let look = json!({"threadId": thread, "messages": []});
    let events = ask_endpoint(&endpoint, &look).await;
    assert!(has(dumps(&messages_in(&events)), "Book me a flight"));
}

#[tokio::test]
async fn test_workflow_endpoint_hydrates_emitted_snapshots_without_invoking_workflow() {
    let count = Count::default();
    let message = json!({
        "id": "assistant-snapshot",
        "role": "assistant",
        "content": "Stored workflow reply",
    });
    let all = json!([message]);
    let told = all.clone();
    let talk = stored(count.starts("snapshotter", move |_, ctx| {
        let state = json!({"type": "STATE_SNAPSHOT", "snapshot": {"active_agent": "flights"}});
        ctx.output(event_value(&state));
        ctx.output(event_value(
            &json!({"type": "MESSAGES_SNAPSHOT", "messages": told}),
        ));
        Ok(())
    }));
    no_error(&talk.say("Start workflow").await);
    assert_eq!(count.now(), 1);
    let events = talk.look().await;
    assert_eq!(count.now(), 1);
    exactly(
        &events,
        &[
            "RUN_STARTED",
            "STATE_SNAPSHOT",
            "MESSAGES_SNAPSHOT",
            "RUN_FINISHED",
        ],
    );
    assert_eq!(events[1]["snapshot"], json!({"active_agent": "flights"}));
    assert_eq!(events[2]["messages"], all);
}

#[tokio::test]
async fn test_workflow_endpoint_hydrates_synthesized_text_and_tool_snapshot() {
    let count = Count::default();
    let talk = stored(count.starts("responder", |_, ctx| {
        let call = call("lookup_weather", "call-1", r#"{"city":"SF"}"#);
        let both = [content(&call), content(&function_result("call-1", "72F"))];
        ctx.output("Workflow answer".to_owned());
        ctx.output::<Vec<Content>, _>(both.to_vec());
        ctx.output(DataValue::json(json!({"diagnostic": "not persisted"})));
        Ok(())
    }));
    let first =
        json!({"messages": [{"id": "user-1", "role": "user", "content": "Start workflow"}]});
    no_error(&talk.send(&first).await);
    let events = talk.look().await;
    assert_eq!(count.now(), 1);
    exactly(
        &events,
        &["RUN_STARTED", "MESSAGES_SNAPSHOT", "RUN_FINISHED"],
    );
    let messages = &events[1]["messages"];
    let any = |role: &str, text: &str| {
        items(messages).any(|one| one["role"] == role && one["content"] == text)
    };
    assert!(any("user", "Start workflow"));
    assert!(any("assistant", "Workflow answer"));
    assert!(any("tool", "72F"));
    let calls = items(messages).filter(|one| is_filled(&one["toolCalls"]));
    let calls: Vec<_> = calls.collect();
    assert_eq!(calls.len(), 1);
    let call = &calls[0]["toolCalls"][0];
    assert_eq!(call["id"], "call-1");
    let function = json!({"name": "lookup_weather", "arguments": r#"{"city":"SF"}"#});
    assert_eq!(call["function"], function);
    let result = items(messages).find(|one| one["role"] == "tool").unwrap();
    assert_eq!(result["toolCallId"], "call-1");
}

#[tokio::test]
async fn test_workflow_endpoint_hydrates_interrupted_thread_without_invoking_workflow() {
    let count = Count::default();
    let talk = stored(count.starts("requester", |_, ctx| {
        let state = json!({"type": "STATE_SNAPSHOT", "snapshot": {"step": "approval"}});
        ctx.output(event_value(&state));
        asks_approval(ctx);
        Ok(())
    }));
    assert_eq!(
        talk.ask("Start workflow").await[0]["id"],
        "workflow-approval"
    );
    let events = talk.look().await;
    assert_eq!(count.now(), 1);
    exactly(
        &events,
        &[
            "RUN_STARTED",
            "STATE_SNAPSHOT",
            "MESSAGES_SNAPSHOT",
            "RUN_FINISHED",
        ],
    );
    assert_eq!(events[1]["snapshot"], json!({"step": "approval"}));
    let interrupt = &interrupts_in(&events)[0];
    assert_eq!(interrupt["id"], "workflow-approval");
    assert_eq!(interrupt["message"], "Approve workflow step");
}

#[tokio::test]
async fn test_workflow_endpoint_run_error_does_not_overwrite_previous_snapshot() {
    let count = Count::default();
    let talk = stored(count.starts("responder", |run, ctx| {
        if run > 1 {
            return Err(Error::new(ErrorKind::Other, "workflow exploded").into());
        }
        ctx.output("Stable workflow reply".to_owned());
        Ok(())
    }));
    no_error(&talk.say("Start workflow").await);
    has_type(&talk.say("Break workflow").await, "RUN_ERROR");
    assert_eq!(count.now(), 2);
    let texts = contents(&messages_in(&talk.look().await));
    assert_eq!(count.now(), 2);
    assert!(has(&texts, "Stable workflow reply"));
    assert!(!has(&texts, "Break workflow"));
}

#[tokio::test]
async fn test_workflow_preserves_history_across_turns() {
    let count = Count::default();
    let talk = stored(count.starts("responder", |run, ctx| {
        ctx.output(format!("Workflow reply {run}"));
        Ok(())
    }));
    no_error(&talk.say("First question").await);
    no_error(&talk.say("Second question").await);
    assert_eq!(count.now(), 2);
    let expected = [
        "First question",
        "Workflow reply 1",
        "Second question",
        "Workflow reply 2",
    ];
    assert_eq!(contents(&messages_in(&talk.look().await)), json!(expected));
    assert_eq!(count.now(), 2);
}

#[tokio::test]
async fn test_workflow_resume_preserves_persisted_history() {
    let talk = stored(flight_choice());
    no_error(&talk.say("First question").await);
    let events = talk.resume(&[choose("United")]).await;
    no_error(&events);
    let events = talk.look().await;
    let texts = contents(&messages_in(&events));
    assert!(has(&texts, "First question"));
    assert!(has(&texts, "Booked United"));
    is_over(&events);
}

#[tokio::test]
async fn test_workflow_endpoint_cancelled_resume_clears_persisted_interrupt() {
    let count = Count::default();
    let talk = stored(count.starts("requester", |_, ctx| {
        asks_approval(ctx);
        Ok(())
    }));
    assert_eq!(
        talk.ask("Start workflow").await[0]["id"],
        "workflow-approval"
    );
    let events = talk.resume(&[cancel("workflow-approval")]).await;
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
    is_over(&talk.look().await);
    assert_eq!(count.now(), 1);
}

#[tokio::test]
async fn test_workflow_endpoint_snapshot_save_failure_does_not_emit_run_error() {
    let source = workflow::yields(vec![say("Workflow reply")]);
    let talk = Talk::scoped(source.snapshots(FailingStore), "workflow-thread");
    let events = talk.say("Hello").await;
    has_type(&events, "RUN_FINISHED");
    no_error(&events);
}
