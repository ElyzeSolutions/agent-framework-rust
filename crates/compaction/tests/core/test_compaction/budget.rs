use std::sync::Arc;

use agent_framework_compaction::{
    SlidingWindowStrategy, TokenBudgetComposedStrategy, visible_tokens,
};
use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{CharacterEstimate, MessageList};

use crate::support::{assistant, compact, system, user, visible};

fn budget(
    tokens: u64,
    strategies: Vec<Arc<dyn CompactionStrategy>>,
) -> TokenBudgetComposedStrategy {
    TokenBudgetComposedStrategy::new(tokens, Arc::new(CharacterEstimate), strategies)
}

#[tokio::test]
async fn test_token_budget_composed_strategy_meets_budget_or_falls_back() {
    let messages = vec![
        system("system"),
        user(&"user ".repeat(10)),
        assistant(&"assistant ".repeat(2)),
    ];
    let mut list = MessageList::from(messages);
    let window = Arc::new(SlidingWindowStrategy::new(1).unwrap());
    assert!(compact(&budget(70, vec![window]), &mut list).await);
    assert!(visible_tokens(&list) <= 70);
}

#[tokio::test]
async fn test_token_budget_composed_strategy_keeps_latest_group_when_all_groups_exceed_budget() {
    let messages = vec![system(&"system ".repeat(100)), user(&"latest ".repeat(100))];
    let mut list = MessageList::from(messages);
    assert!(compact(&budget(1, vec![]), &mut list).await);
    let visible = visible(&list);
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0], *list.entries()[1].message);
}

#[tokio::test]
async fn test_token_budget_composed_strategy_keeps_last_system_group_when_no_user_group_exists() {
    let mut list = MessageList::from(vec![system(&"system ".repeat(100))]);
    assert!(!compact(&budget(1, vec![]), &mut list).await);
    assert_eq!(visible(&list).len(), 1);
}
