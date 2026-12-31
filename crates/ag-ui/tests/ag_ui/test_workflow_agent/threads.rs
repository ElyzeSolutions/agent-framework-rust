//! Own instances for each thread, and requests that name no thread.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::AgUiWorkflow;

use super::{By, NOBODY, choice, choice_in, choices, is_not_found, reported};
use crate::support::*;

type Threads = Arc<Mutex<Vec<String>>>;

/// A runner with an instance for each thread, and the threads in the order of their instances.
fn factory(handled: &Ran) -> (AgUiWorkflow, Threads) {
    let threads = Threads::default();
    let (log, handled) = (Arc::clone(&threads), handled.clone());
    let runner = AgUiWorkflow::per_thread(move |thread| {
        log.lock().unwrap().push(thread.to_owned());
        Ok(choices(&handled))
    });
    (runner, threads)
}

fn all(threads: &Threads) -> Vec<String> {
    threads.lock().unwrap().clone()
}

#[tokio::test]
async fn test_workflow_wrapper_factory_is_thread_scoped() {
    let (runner, threads) = factory(&Ran::new());
    let first = By(None, Some("thread-a"));
    let events = first.start(&runner).await;
    assert_eq!(interrupts_in(&events)[0]["id"], "choice");
    let events = first.choose(&runner).await;
    no_error(&events);
    is_over(&events);
    assert_eq!(all(&threads), ["thread-a"]);

    let events = By(None, Some("thread-b")).start(&runner).await;
    assert_eq!(interrupts_in(&events)[0]["id"], "choice");
    assert_eq!(all(&threads), ["thread-a", "thread-b"]);

    runner.clear_thread("thread-a", None);
    first.start(&runner).await;
    assert_eq!(all(&threads), ["thread-a", "thread-b", "thread-a"]);
}

#[tokio::test]
async fn test_workflow_wrapper_omitted_thread_id_binds_live_interrupt_to_reported_id() {
    let handled = Ran::new();
    let runner = AgUiWorkflow::new(choices(&handled));
    let events = NOBODY.start(&runner).await;
    assert_eq!(interrupts_in(&events)[0]["id"], "choice");
    let thread = reported(&events);
    assert_eq!(first(&events, "RUN_FINISHED")["threadId"], json!(thread));
    is_not_found(&NOBODY.choose(&runner).await);
    is_not_found(&NOBODY.send(&runner, &choice_in("other-thread")).await);
    assert_eq!(handled.all(), [""; 0]);

    let events = NOBODY.send(&runner, &choice_in(&thread)).await;
    no_error(&events);
    assert_eq!(reported(&events), thread);
    assert_eq!(handled.all(), ["a"]);
}

#[tokio::test]
async fn test_workflow_wrapper_factory_receives_reported_thread_id_when_omitted() {
    let handled = Ran::new();
    let (runner, threads) = factory(&handled);
    let thread = reported(&NOBODY.start(&runner).await);
    assert_eq!(all(&threads), [thread.as_str()]);
    no_error(&NOBODY.send(&runner, &choice_in(&thread)).await);
    assert_eq!(handled.all(), ["a"]);
    assert_eq!(all(&threads), [thread.as_str()]);

    NOBODY.start(&runner).await;
    assert_eq!(all(&threads).len(), 2);
    assert_ne!(all(&threads)[1], thread);
}

#[tokio::test]
async fn test_workflow_wrapper_treats_empty_thread_ids_as_omitted() {
    let handled = Ran::new();
    let runner = AgUiWorkflow::new(choices(&handled));
    let input = joined(&[user("start"), json!({"thread_id": ""})]);
    let thread = reported(&NOBODY.send(&runner, &input).await);
    assert_ne!(thread, "");
    no_error(&NOBODY.send(&runner, &choice_in(&thread)).await);
    assert_eq!(handled.all(), ["a"]);
}

#[tokio::test]
async fn test_workflow_wrapper_factory_rejects_continuations_without_thread_id() {
    let asked = json!({
        "id": "choice",
        "type": "function",
        "function": {"name": "choose", "arguments": "{}"},
    });
    let result =
        |content: &str| json!({"role": "tool", "toolCallId": "choice", "content": content});
    let approval = json!([
        {"role": "assistant", "content": "", "toolCalls": [asked]},
        result(r#"{"accepted": true}"#),
    ]);
    for continuation in [
        choice(),
        json!({"messages": [result(r#"{"selection": "a"}"#)]}),
        json!({"messages": approval}),
    ] {
        let handled = Ran::new();
        let (runner, threads) = factory(&handled);
        let thread = reported(&NOBODY.start(&runner).await);
        is_not_found(&NOBODY.send(&runner, &continuation).await);
        assert_eq!(all(&threads), [thread.as_str()]);
        assert_eq!(handled.all(), [""; 0]);
        no_error(&NOBODY.send(&runner, &choice_in(&thread)).await);
        assert_eq!(handled.all(), ["a"]);
    }
}

#[tokio::test]
async fn test_workflow_wrapper_factory_runs_requests_without_responses_when_thread_id_is_omitted() {
    let handled = Ran::new();
    let (runner, threads) = factory(&handled);
    let one = reported(&NOBODY.start(&runner).await);
    let two = reported(&NOBODY.start(&runner).await);
    assert_ne!(one, two);
    assert_eq!(all(&threads), [one, two]);
    assert_eq!(handled.all(), [""; 0]);
}
