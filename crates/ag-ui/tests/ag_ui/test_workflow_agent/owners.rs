//! Only the scope and the thread that got a question answer it, also when a program gives one instance to all.

use std::sync::Arc;

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_testkit::in_time;
use tokio::sync::Notify;

use super::{By, OWNER, asks_choice, choice, choices, is_not_found, named, records};
use crate::support::workflow::starts;
use crate::support::*;

const OTHERS: [By; 3] = [
    By(Some("scope-b"), Some("thread-a")),
    By(Some("scope-b"), Some("thread-b")),
    By(Some("scope-a"), Some("thread-b")),
];

/// A factory that wrongly gives the same workflow each time.
fn same(handled: &Ran) -> AgUiWorkflow {
    let shared = choices(handled);
    AgUiWorkflow::per_thread(move |_| Ok(shared.clone()))
}

#[tokio::test]
async fn test_workflow_wrapper_factory_resume_requires_owning_thread() {
    let result =
        json!({"role": "tool", "toolCallId": "choice", "content": r#"{"selection": "a"}"#});
    let continuations = [
        choice(),
        json!({"messages": [result]}),
        json!({"messages": [], "resume": [cancel("choice")]}),
    ];
    for continuation in &continuations {
        for other in OTHERS {
            let handled = Ran::new();
            let runner = same(&handled);
            let events = OWNER.start(&runner).await;
            assert_eq!(interrupts_in(&events)[0]["id"], "choice");
            is_not_found(&other.send(&runner, continuation).await);
            assert_eq!(handled.all(), [""; 0]);
            no_error(&OWNER.choose(&runner).await);
            assert_eq!(handled.all(), ["a"]);
        }
    }
}

#[tokio::test]
async fn test_workflow_wrapper_factory_new_run_leaves_pending_interrupt_unchanged() {
    for other in OTHERS {
        let handled = Ran::new();
        let runner = same(&handled);
        OWNER.start(&runner).await;
        let events = other.start(&runner).await;
        is_not_found(&events);
        assert_eq!(of_type(&events, "RUN_FINISHED"), json!([]));
        no_error(&OWNER.choose(&runner).await);
        assert_eq!(handled.all(), ["a"]);
    }
}

#[tokio::test]
async fn test_workflow_wrapper_factory_concurrent_run_is_refused() {
    let handled = Ran::new();
    let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (starting, go_on) = (Arc::clone(&started), Arc::clone(&release));
    let gated = starts("gated_requester", move |ctx| {
        let (starting, go_on) = (Arc::clone(&starting), Arc::clone(&go_on));
        async move {
            starting.notify_one();
            go_on.notified().await;
            asks_choice(&ctx);
            Ok(())
        }
    });
    let shared = named(records(gated, &handled));
    let runner = AgUiWorkflow::per_thread(move |_| Ok(shared.clone()));

    let first = tokio::spawn({
        let runner = runner.clone();
        async move { OWNER.start(&runner).await }
    });
    in_time(started.notified()).await;
    let other = By(Some("scope-b"), Some("thread-b"));
    for input in [choice(), user("start")] {
        let events = other.send(&runner, &input).await;
        has_type(&events, "RUN_ERROR");
        assert_eq!(of_type(&events, "RUN_FINISHED"), json!([]));
    }
    assert_eq!(handled.all(), [""; 0]);

    release.notify_one();
    let events = in_time(first).await.unwrap();
    assert_eq!(interrupts_in(&events)[0]["id"], "choice");
    is_not_found(&other.choose(&runner).await);
    no_error(&OWNER.choose(&runner).await);
    assert_eq!(handled.all(), ["a"]);
}

#[tokio::test]
async fn test_workflow_wrapper_factory_new_workflows_pause_and_resume_per_thread() {
    let handled = Ran::new();
    let log = handled.clone();
    let runner = AgUiWorkflow::per_thread(move |_| Ok(choices(&log)));
    let owners = [OWNER, By(Some("scope-b"), Some("thread-b"))];
    for owner in owners {
        no_error(&owner.start(&runner).await);
    }
    for owner in owners {
        no_error(&owner.choose(&runner).await);
    }
    assert_eq!(handled.all(), ["a", "a"]);
}
