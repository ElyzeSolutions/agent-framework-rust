//! `TodoCompletionLoopEvaluatorTests.cs`

use agent_framework_core::{AgentInfo, Session};
use agent_framework_harness::TodoProvider;
use agent_framework_harness::looping::{LoopCondition as _, LoopRound, TodosRemaining};
use agent_framework_harness::todo::{TodoItem, TodoList, TodoSessionStore, TodoStore as _};

use super::next_text;

#[tokio::test]
async fn evaluate_async_custom_template_is_honored_async() {
    let session = Session::new();
    let list = TodoList::new(vec![TodoItem::new(1, "Remaining task")], 2);
    let saved = TodoSessionStore.save(&session, TodoProvider::ID, list);
    saved.await.unwrap();
    let text = "Keep going. Open ({remaining_todo_count}):\n{remaining_todos}";
    let condition = TodosRemaining::new(&TodoProvider::new()).with_text(text);
    let round = LoopRound::new(AgentInfo::default(), Some(session));
    let decision = condition.decide(&round).await.unwrap();
    assert!(decision.goes_on());
    let expected = "Keep going. Open (1):\n- Remaining task";
    assert_eq!(next_text(&decision).as_deref(), Some(expected));
}
