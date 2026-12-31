use crate::host::{Echo, app};

/// The code of an orchestration gets its context from the SDK, so there is only one kind of context.
#[test]
fn test_accepts_the_durabletask_orchestration_context() {
    let app = app([Echo::named("Writer")]);

    assert_eq!(app.orchestrated_agent("Writer").unwrap().name(), "Writer");
}
