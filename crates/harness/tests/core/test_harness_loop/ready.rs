//! The conditions for a todo list.

use agent_framework_core::types::Message;
use agent_framework_core::{AgentInfo, Session};
use agent_framework_harness::looping::{Decision, LoopCondition, LoopRound, TodosRemaining};
use agent_framework_harness::mode::Notice;
use agent_framework_harness::todo::{TodoItem, TodoList, TodoSessionStore, TodoStore};
use agent_framework_harness::{ModeProvider, TodoProvider};

/// Asks a condition after a round of this session.
async fn decide(condition: &impl LoopCondition, session: Option<&Session>) -> Decision {
    let round = LoopRound::new(AgentInfo::default(), session.cloned());
    condition.decide(&round).await.unwrap()
}

async fn goes_on(condition: &TodosRemaining, session: &Session) -> bool {
    decide(condition, Some(session)).await.goes_on()
}

/// A session with these items. `true`: the item is done.
async fn with_todos(items: &[(&str, bool)]) -> Session {
    let session = Session::new();
    save(&session, items).await;
    session
}

async fn save(session: &Session, items: &[(&str, bool)]) {
    let list = items.iter().zip(1..).map(|((title, is_complete), id)| {
        let mut item = TodoItem::new(id, *title);
        item.is_complete = *is_complete;
        item
    });
    let list = TodoList::new(list.collect(), 1);
    let store = TodoSessionStore;
    store.save(session, TodoProvider::ID, list).await.unwrap();
}

#[tokio::test]
async fn test_todos_remaining_reflects_store_state() {
    let condition = TodosRemaining::new(&TodoProvider::new());
    let session = Session::new();
    assert!(!goes_on(&condition, &session).await);
    save(&session, &[("open", false)]).await;
    assert!(goes_on(&condition, &session).await);
    save(&session, &[("open", true)]).await;
    assert!(!goes_on(&condition, &session).await);
}

/// The condition has its provider, so only the session can be missing.
#[tokio::test]
async fn test_todos_remaining_requires_session_agent_and_provider() {
    let condition = TodosRemaining::new(&TodoProvider::new());
    let session = with_todos(&[("open", false)]).await;
    assert!(goes_on(&condition, &session).await);
    assert!(!decide(&condition, None).await.goes_on());
}

#[tokio::test]
async fn test_todos_remaining_mode_gating() {
    let modes = ModeProvider::new();
    let session = with_todos(&[("open", false)]).await;
    for name in ["execute", "EXECUTE"] {
        let session = {
            session.remove(ModeProvider::ID);
            session.clone()
        };
        let condition = TodosRemaining::new(&TodoProvider::new());
        let condition = condition.in_modes(&modes, [name]).unwrap();
        // An agent begins in the mode "plan".
        assert!(!goes_on(&condition, &session).await);
        let change = modes.modes().change(&session, "execute", Notice::None);
        change.unwrap();
        assert!(goes_on(&condition, &session).await);
    }
}

#[tokio::test]
async fn test_todos_remaining_modes_none_ignores_mode() {
    let session = with_todos(&[("open", false)]).await;
    assert_eq!(
        ModeProvider::new().modes().current(&session).unwrap(),
        "plan"
    );
    let condition = TodosRemaining::new(&TodoProvider::new());
    assert!(goes_on(&condition, &session).await);
}

#[test]
fn test_todos_remaining_rejects_empty_modes() {
    let condition = TodosRemaining::new(&TodoProvider::new());
    let refused = condition.in_modes(&ModeProvider::new(), [""; 0]);
    refused.unwrap_err();
}

fn input(decision: &Decision) -> Option<String> {
    Some(decision.input()?.iter().map(Message::text).collect())
}

#[tokio::test]
async fn test_todos_remaining_message_lists_open_items() {
    let session = with_todos(&[("first", false), ("second", true), ("third", false)]).await;
    let condition = TodosRemaining::new(&TodoProvider::new());
    let text = input(&decide(&condition, Some(&session)).await).unwrap();
    assert!(text.contains("2 open todo item(s)"), "{text}");
    assert!(text.contains("\n- first\n- third\n"), "{text}");
    assert!(!text.contains("second"), "{text}");
}

#[tokio::test]
async fn test_todos_remaining_message_returns_none_when_unavailable() {
    let condition = TodosRemaining::new(&TodoProvider::new());
    assert_eq!(input(&decide(&condition, None).await), None);
    for items in [&[][..], &[("done", true)]] {
        let session = with_todos(items).await;
        assert_eq!(input(&decide(&condition, Some(&session)).await), None);
    }
}
