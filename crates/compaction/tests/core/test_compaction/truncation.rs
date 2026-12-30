use std::sync::Arc;

use agent_framework_compaction::{TruncationStrategy, visible_tokens};
use agent_framework_core::transcript::CharacterEstimate;
use agent_framework_core::types::{Content, ErrorKind, Role};

use crate::support::{annotated, assistant, call, compact, counted, result, system, user, visible};

fn by_tokens(limit: u64, target: u64) -> TruncationStrategy {
    TruncationStrategy::new(limit, target)
        .unwrap()
        .with_tokenizer(Arc::new(CharacterEstimate))
}

#[tokio::test]
async fn test_truncation_strategy_keeps_system_anchor() {
    let mut list = annotated(vec![
        system("you are helpful"),
        user("u1"),
        assistant("a1"),
        user("u2"),
        assistant("a2"),
    ]);
    let strategy = TruncationStrategy::new(3, 3).unwrap().preserve_system(true);
    assert!(compact(&strategy, &mut list).await);
    assert_eq!(visible(&list)[0].role, Role::SYSTEM);
    assert!(visible(&list).len() <= 3);
}

#[tokio::test]
async fn test_truncation_strategy_compacts_when_token_limit_exceeded() {
    let mut list = counted(vec![
        system("you are helpful"),
        user(&"u1 ".repeat(5)),
        assistant(&"a1 ".repeat(5)),
    ]);
    assert!(compact(&by_tokens(80, 70), &mut list).await);
    assert_eq!(visible(&list)[0].role, Role::SYSTEM);
    assert!(visible_tokens(&list) <= 70);
}

#[tokio::test]
async fn test_truncation_strategy_keeps_latest_group_when_it_exceeds_target() {
    let mut list = counted(vec![user(&"latest ".repeat(200))]);
    assert!(!compact(&by_tokens(20, 10), &mut list).await);
    assert_eq!(visible(&list).len(), 1);
}

#[tokio::test]
async fn test_truncation_strategy_keeps_nonadjacent_tool_pair_atomic() {
    let mut list = counted(vec![
        user(&format!("original request {}", "x".repeat(1600))),
        call("call-1"),
        assistant(&format!(
            "intervening approval traffic {}",
            "y".repeat(1600)
        )),
        result("call-1", "result"),
        user(&format!("follow up {}", "z".repeat(400))),
    ]);
    assert!(compact(&by_tokens(600, 520), &mut list).await);

    let messages = visible(&list);
    let contents: Vec<_> = messages
        .iter()
        .flat_map(|message| &message.contents)
        .collect();
    let calls: Vec<_> = contents
        .iter()
        .filter_map(|part| Content::as_function_call(part))
        .collect();
    let results: Vec<_> = contents
        .iter()
        .filter_map(|part| Content::as_function_result(part))
        .collect();
    let calls: Vec<_> = calls.iter().map(|call| &call.call_id).collect();
    let results: Vec<_> = results.iter().map(|result| &result.call_id).collect();
    assert_eq!(calls, results);
}

#[test]
fn test_truncation_strategy_validates_token_targets() {
    let error = TruncationStrategy::new(3, 4).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(
        error.message(),
        "compact_to must be less than or equal to max_n."
    );
}
