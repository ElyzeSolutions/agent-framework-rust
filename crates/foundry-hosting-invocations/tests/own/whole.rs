//! An agent that says everything at its end.

use agent_framework_core::types::{AgentResponseUpdate, Content, UsageDetails};
use agent_framework_foundry_hosting::MemoryStateStores;

use super::container;
use crate::support::Caller;
use crate::support::tools::asking_at_its_end;

/// Nothing before the end, or something that is no part of the answer.
fn before() -> [Vec<AgentResponseUpdate>; 3] {
    let metadata = AgentResponseUpdate {
        response_id: Some("answer-1".to_owned()),
        ..AgentResponseUpdate::default()
    };
    let counts = AgentResponseUpdate::new(vec![Content::usage(UsageDetails::new())]);
    [Vec::new(), vec![metadata], vec![counts]]
}

#[tokio::test]
async fn an_answer_that_comes_only_at_the_end_is_not_lost() {
    for is_stream in [false, true] {
        for before in before() {
            let host = container(asking_at_its_end(before), &MemoryStateStores::new());
            let caller = Caller::local(host);
            let asked = caller.say("delete it", is_stream).await;
            assert_eq!(asked.text(), "I will delete it.");
            assert_eq!(asked.request_ids().len(), 1, "{asked:?}");
            let done = caller.decide(&asked, true, is_stream).await;
            assert_eq!(done.text(), "Deleted.");
        }
    }
}

/// The parts had the text already, and only the question is new.
#[tokio::test]
async fn a_text_that_the_caller_has_does_not_come_again() {
    let text = AgentResponseUpdate::text_part("I will delete it.");
    let caller = Caller::local(container(
        asking_at_its_end(vec![text]),
        &MemoryStateStores::new(),
    ));
    let asked = caller.say("delete it", true).await;
    assert_eq!(asked.deltas(), ["I will delete it."]);
    assert_eq!(asked.request_ids().len(), 1);
}
