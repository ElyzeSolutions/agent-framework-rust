//! One participant after the other, as an orchestrator says.

use agent_framework_orchestrations::GroupChatBuilder;

use super::{hello, speakers};
use crate::common::echo;
use crate::test_group_chat::each_once;

fn two() -> GroupChatBuilder {
    let builder = GroupChatBuilder::new([echo("alpha"), echo("beta")]);
    builder.max_rounds(2).select(each_once)
}

#[tokio::test]
async fn test_group_chat_default_only_orchestrator_is_output() {
    let events = hello(&two().build().unwrap()).await;
    let expected = (vec!["group_chat_orchestrator".to_owned()], vec![]);
    assert_eq!(speakers(&events), expected);
}

#[tokio::test]
async fn test_group_chat_output_from_designates_workflow_output_participants() {
    let workflow = two().output_from(["alpha", "beta"]).build().unwrap();
    let events = hello(&workflow).await;
    assert_eq!(
        speakers(&events).0,
        ["alpha", "beta", "group_chat_orchestrator"]
    );
}

#[tokio::test]
async fn test_group_chat_intermediate_output_from_surface_as_intermediate() {
    let workflow = two().intermediate_from(["alpha", "beta"]).build().unwrap();
    let events = hello(&workflow).await;
    let (ends, progress) = speakers(&events);
    assert_eq!(ends, ["group_chat_orchestrator"]);
    assert_eq!(progress, ["alpha", "beta"]);
}
