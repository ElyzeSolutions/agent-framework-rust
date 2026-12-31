//! `RoundRobinGroupChatManagerTests.cs`

use agent_framework_orchestrations::{GroupChatBuilder, GroupChatManager as _, RoundRobinManager};
use serde_json::{Value, json};

use crate::common::{done, echo};

/// A new input begins again with the first participant.
#[tokio::test]
async fn round_robin_group_chat_reset_resets_iteration_count_and_agent_index_async() {
    let agents = ["agent1", "agent2"].map(echo);
    let builder = GroupChatBuilder::new(&agents).manager(RoundRobinManager::new);
    let workflow = builder.max_rounds(1).build().unwrap();
    for runs in 1..=3 {
        done(workflow.run("go".to_owned())).await;
        assert_eq!(agents.each_ref().map(|one| one.runs()), [runs, 0]);
    }
}

#[test]
fn round_robin_group_chat_restore_without_checkpoint_defaults_to_zero_state_async() {
    let manager = RoundRobinManager::new();
    manager.restore(json!(2)).unwrap();
    assert_eq!(manager.save().unwrap(), 2);
    manager.restore(Value::Null).unwrap();
    assert_eq!(manager.save().unwrap(), 0);
}
