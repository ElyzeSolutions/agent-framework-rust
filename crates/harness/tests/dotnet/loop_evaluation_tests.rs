//! `LoopEvaluationTests.cs`

use agent_framework_harness::looping::Decision;

#[test]
fn continue_whitespace_feedback_normalizes_to_null() {
    let decision = Decision::go_on().with_feedback("   ");
    assert!(decision.goes_on());
    assert_eq!(decision.feedback(), None);
}
