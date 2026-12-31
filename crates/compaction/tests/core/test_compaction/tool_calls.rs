use agent_framework_compaction::SelectiveToolCallCompactionStrategy;

use crate::support::{annotated, assistant, call, compact, hidden, result, user};

#[tokio::test]
async fn test_selective_tool_call_strategy_excludes_older_tool_groups() {
    let mut list = annotated(vec![
        user("u"),
        call("call-1"),
        result("call-1", "r1"),
        call("call-2"),
        result("call-2", "r2"),
        assistant("done"),
    ]);
    assert!(compact(&SelectiveToolCallCompactionStrategy::new(1), &mut list).await);
    assert_eq!(hidden(&list), [false, true, true, false, false, false]);
}

#[tokio::test]
async fn test_selective_tool_call_strategy_with_zero_removes_assistant_tool_pair() {
    let mut list = annotated(vec![
        user("u"),
        call("call-1"),
        result("call-1", "r1"),
        assistant("done"),
    ]);
    assert!(compact(&SelectiveToolCallCompactionStrategy::new(0), &mut list).await);
    assert_eq!(hidden(&list), [false, true, true, false]);
}
