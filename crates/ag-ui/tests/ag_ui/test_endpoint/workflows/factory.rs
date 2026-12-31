//! An own instance of the workflow for each thread of each scope.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiWorkflow, RequestFacts};

use super::by_tenant;
use crate::support::workflow::{alone, run_as, starts};
use crate::support::*;

/// A runner that makes a workflow for each thread, and the threads for which it made one.
fn factory() -> (AgUiWorkflow, Arc<Mutex<Vec<String>>>) {
    let made = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&made);
    let source = AgUiWorkflow::per_thread(move |thread| {
        log.lock().unwrap().push(thread.to_owned());
        Ok(alone(starts("responder", |ctx| async move {
            ctx.output("Workflow response".to_owned());
            Ok(())
        })))
    });
    (source, made)
}

#[tokio::test]
async fn test_workflow_factory_cache_is_scoped_by_snapshot_scope() {
    async fn go(runner: &AgUiWorkflow, tenant: &str) {
        let input = user_in("thread-1", "Hello");
        let events = run_as(runner, &input, RequestFacts::scoped(tenant)).await;
        no_error(&events);
    }
    let (runner, made) = factory();
    let count = || made.lock().unwrap().len();
    go(&runner, "tenant-a").await;
    go(&runner, "tenant-b").await;
    assert_eq!(count(), 2);
    go(&runner, "tenant-a").await;
    assert_eq!(count(), 2);

    runner.clear_thread("thread-1", Some("tenant-a"));
    go(&runner, "tenant-a").await;
    assert_eq!(count(), 3);
    go(&runner, "tenant-b").await;
    assert_eq!(count(), 3);

    runner.clear_thread("thread-1", None);
    go(&runner, "tenant-b").await;
    assert_eq!(count(), 4);
}

#[tokio::test]
async fn test_workflow_factory_cache_is_scoped_by_resolver_without_snapshot_store() {
    let (runner, made) = factory();
    let endpoint = by_tenant(runner);
    for (tenant, count) in [("tenant-a", 1), ("tenant-b", 2), ("tenant-a", 2)] {
        let tenant = json!({"forwardedProps": {"tenant": tenant}});
        let input = joined(&[user_in("thread-1", "Hello"), tenant]);
        no_error(&ask_endpoint(&endpoint, &input).await);
        assert_eq!(made.lock().unwrap().len(), count);
    }
    assert_eq!(*made.lock().unwrap(), ["thread-1", "thread-1"]);
}
