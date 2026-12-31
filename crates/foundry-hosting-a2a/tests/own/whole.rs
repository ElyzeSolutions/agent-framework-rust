//! An agent that says everything at its end.

use agent_framework_core::types::{AgentResponseUpdate, Content, UsageDetails};
use agent_framework_foundry_hosting::MemoryStateStores;

use super::container;
use crate::support::tools::asking_at_its_end;
use crate::support::{answer, decide, on, request_ids, state, text, texts};

#[tokio::test]
async fn a_question_that_comes_only_at_the_end_is_not_lost() {
    let metadata = AgentResponseUpdate {
        response_id: Some("answer-1".to_owned()),
        ..AgentResponseUpdate::default()
    };
    let counts = AgentResponseUpdate::new(vec![Content::usage(UsageDetails::new())]);
    // The last one had the text already, and only the question is new.
    let said = AgentResponseUpdate::text_part("I will delete it.");
    for before in [Vec::new(), vec![metadata], vec![counts], vec![said]] {
        let caller = container(asking_at_its_end(before), &MemoryStateStores::new());
        let task = caller.send(text("delete it")).await;
        assert_eq!(state(&task), "TASK_STATE_INPUT_REQUIRED");
        assert_eq!(answer(&task), ["I will delete it."]);
        let ids = request_ids(&task);
        assert_eq!(ids.len(), 1);
        let done = caller.send(on(&task, decide(&ids, true))).await;
        assert_eq!(state(&done), "TASK_STATE_COMPLETED", "{done}");
        assert_eq!(texts(&done["artifacts"][1]), ["Deleted."]);
    }
}
