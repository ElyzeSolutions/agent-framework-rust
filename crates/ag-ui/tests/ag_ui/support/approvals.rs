//! Questions and decisions for the store of approvals.

use std::time::Duration;

use agent_framework_ag_ui::{
    Approval, ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalOwner,
    ApprovalStatus, ApprovalStore, ApprovalThread, Decided, NewApproval, Permit,
};
use agent_framework_core::types::Content;
use agent_framework_testkit::ManualClock;
use std::sync::Arc;

/// A thread. `tenant/thread` has a scope.
pub fn at(place: &str) -> ApprovalThread {
    let (scope, thread) = match place.split_once('/') {
        Some((scope, thread)) => (Some(scope), thread),
        None => (None, place),
    };
    ApprovalThread::new(scope, thread).expect("a thread")
}

/// The question `approval-<name>` about the call `call-<name>` of a local tool.
pub fn question(place: &str, name: &str, arguments: &str) -> NewApproval {
    let (interrupt, call) = (format!("approval-{name}"), format!("call-{name}"));
    let owner = ApprovalOwner::Local;
    NewApproval::new(
        owner,
        at(place),
        &interrupt,
        &call,
        "write_record",
        arguments,
    )
}

/// Asks it.
pub fn ask(store: &ApprovalStore, place: &str, name: &str, arguments: &str) -> Approval {
    let asked = store.ask(question(place, name, arguments));
    asked.expect("the question must fit")
}

pub fn yes(name: &str, arguments: &str) -> ApprovalDecision {
    ApprovalDecision::new(&format!("approval-{name}"), true, arguments)
}

pub fn no(name: &str, arguments: &str) -> ApprovalDecision {
    ApprovalDecision::new(&format!("approval-{name}"), false, arguments)
}

pub fn decide(
    store: &ApprovalStore,
    place: &str,
    decisions: &[ApprovalDecision],
) -> Result<Decided, ApprovalError> {
    store.decide(&at(place), decisions, &[])
}

/// One yes that gives one permission.
pub fn claim(store: &ApprovalStore, place: &str, decision: ApprovalDecision) -> Permit {
    let decided = decide(store, place, &[decision]).expect("the decision must fit");
    let [permit] = <[Permit; 1]>::try_from(decided.permits).expect("one permission");
    permit
}

pub fn status(store: &ApprovalStore, id: ApprovalId) -> ApprovalStatus {
    store.get(id).expect("the approval must be there").status
}

/// Runs the call as its owner: start, work, and the result. Without a result the run is gone.
pub fn execute(
    store: &ApprovalStore,
    permit: &Permit,
    work: impl FnOnce() -> Option<Content>,
) -> Result<Option<ApprovalOutcome>, ApprovalError> {
    store.begin(permit, permit.owner)?;
    if let Some(content) = work() {
        return store.settle(permit, vec![content]).map(Some);
    }
    store.recover(permit);
    Ok(None)
}

/// The call gave this result.
pub fn done(
    store: &ApprovalStore,
    permit: &Permit,
    call_id: &str,
    result: &str,
) -> ApprovalOutcome {
    let outcome = execute(store, permit, || {
        Some(Content::function_result(call_id, result))
    });
    outcome.expect("the owner").expect("an outcome")
}

/// A store with this clock.
pub fn with_clock(store: ApprovalStore) -> (ApprovalStore, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new());
    let shared = Arc::<ManualClock>::clone(&clock);
    (store.clock(shared), clock)
}

pub const fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}
