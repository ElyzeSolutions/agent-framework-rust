//! Python: `TestWorkflowAgentAuthorName`.

use agent_framework_core::types::AgentResponseUpdate;
use agent_framework_workflows::WorkflowBuilder;

use super::{agent, live, simple, two, yielding};

fn authors(updates: &[AgentResponseUpdate]) -> Vec<&str> {
    let authors = updates.iter();
    authors
        .filter_map(|update| update.author_name.as_deref())
        .collect()
}

#[tokio::test]
async fn test_agent_response_update_gets_executor_id_as_author_name() {
    let start = simple("my_executor_id", "Response", true);
    let agent = agent(&WorkflowBuilder::new(&start).build().unwrap());
    let (updates, _) = live(&agent, "Hello").await;
    assert_eq!(authors(&updates), ["my_executor_id"]);
}

#[tokio::test]
async fn test_agent_response_update_preserves_existing_author_name() {
    let update = AgentResponseUpdate {
        author_name: Some("custom_author_name".into()),
        ..AgentResponseUpdate::text_part("Response with author")
    };
    let (updates, _) = live(&agent(&yielding(vec![update])), "Hello").await;
    assert_eq!(authors(&updates), ["custom_author_name"]);
}

#[tokio::test]
async fn test_multiple_executors_have_distinct_author_names() {
    let workflow = two(("first_executor", "First"), ("second_executor", "Second"));
    let (updates, _) = live(&agent(&workflow), "Hello").await;
    assert_eq!(authors(&updates), ["first_executor", "second_executor"]);
}
