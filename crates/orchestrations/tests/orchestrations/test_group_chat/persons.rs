//! A person looks at the answers.

use agent_framework_orchestrations::{AgentRequestInfoResponse, GroupChatBuilder};

use super::{LIMIT, each_once, two};
use crate::common::{echo, outputs, pairs, streamed};
use crate::helpers::questions;

#[tokio::test]
async fn test_group_chat_with_request_info_filtering() {
    let workflow = two().with_request_info_for(["beta"]).build().unwrap();
    let events = streamed(workflow.run("test task".to_owned())).await;
    let questions = questions(&events);
    assert_eq!(questions.len(), 1);
    assert_eq!(&*questions[0].source_executor_id, "beta");
    assert_eq!(outputs(&events), []);

    let id = questions[0].request_id.clone();
    let run = workflow.resume();
    let events = streamed(run.answer(id, AgentRequestInfoResponse::approve())).await;
    let expected = [("group_chat_orchestrator", LIMIT)];
    assert_eq!(outputs(&events), pairs(&expected));
}

#[tokio::test]
async fn test_group_chat_with_request_info_no_filter_pauses_all() {
    let builder = GroupChatBuilder::new([echo("alpha")]).max_rounds(1);
    let workflow = builder.select(each_once).with_request_info();
    let run = workflow.build().unwrap().run("test task".to_owned());
    let events = streamed(run).await;
    let questions = questions(&events);
    assert_eq!(questions.len(), 1);
    assert_eq!(&*questions[0].source_executor_id, "alpha");
}

/// The methods give the builder back, so the calls stand in one chain.
#[test]
fn test_group_chat_builder_with_request_info_returns_self() {
    let builder: GroupChatBuilder = two().with_request_info();
    let builder: GroupChatBuilder = builder.with_request_info_for(["alpha"]);
    builder.build().unwrap();
}
