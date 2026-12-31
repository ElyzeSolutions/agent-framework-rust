//! From the request to the end.

use super::*;

#[tokio::test]
async fn test_full_execution_flow_with_responses() {
    let agent = FakeAgent::saying("Hello user");
    let events = events(&executor(&agent), context("Hello agent")).await;
    let expected = [
        TaskState::Submitted,
        TaskState::Working,
        TaskState::Completed,
    ];
    assert_eq!(states(&events), expected);
    let results = results(&events);
    assert_eq!(results.len(), 1);
    assert_eq!(text(&results[0].artifact.parts[0]), "Hello user");
}
