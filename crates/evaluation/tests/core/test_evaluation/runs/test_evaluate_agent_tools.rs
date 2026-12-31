use agent_framework_core::types::Message;
use agent_framework_evaluation::{AgentEvaluation, Check, EvalCase};
use agent_framework_testkit::{FakeClient, Reply};

use super::*;

/// Passes when the item has the tools for skills, and none of them can run.
fn has_skill_tools() -> Check {
    Check::new("has_skill_tools", |item: &EvalItem| {
        names(&item.tools) == SKILL_TOOLS && item.tools.iter().all(is_declaration)
    })
}

#[tokio::test]
async fn test_tool_free_stream_updates_preserve_empty_snapshot() {
    for is_empty in [false, true] {
        let empty = is_empty.then(|| Reply::Updates(Vec::new()));
        let agent = ChatAgent::builder(FakeClient::new(empty)).build().unwrap();
        let answered = run(&agent, "No tools", true).await;
        assert_ne!(answered.updates.len(), 0);
        let [_, last, joined] = &answered.all[..] else {
            panic!("a stream has three forms");
        };
        assert_eq!(joined.text(), last.text());
        assert_eq!(joined.messages.len(), last.messages.len());
        if is_empty {
            assert_eq!(last.messages, Vec::<Message>::new());
        }
        let unrelated = says("unrelated", "", no_arguments(), "");
        let now = ChatAgent::builder(FakeClient::default()).tools(unrelated);
        let now = now.build().unwrap();
        for answer in &answered.all {
            assert_eq!(answer.additional_properties[TOOL_DEFINITIONS], json!({}));
            let item = EvalItem::from_answer("No tools", answer);
            assert_eq!(
                item.with_tools_of(answer, Some(&now)).unwrap().tools.len(),
                0
            );
        }
    }
}

#[tokio::test]
async fn test_evaluate_agent_includes_skill_tools() {
    let (skills, _) = Skills::new();
    let agent = ChatAgent::builder(FakeClient::default()).provider(skills);
    let agent = agent.build().unwrap();
    let evaluation = AgentEvaluation::new(["Test"]).agent(&agent);
    let results = in_time(evaluation.check(has_skill_tools()).run()).await;
    assert_eq!(results.unwrap()[0].passed(), 1);
}

#[tokio::test]
async fn test_evaluate_existing_response_discovers_skill_tools() {
    let (skills, runs) = Skills::new();
    let client = FakeClient::default();
    let agent = ChatAgent::builder(client.clone()).provider(skills);
    let answered = run(&agent.build().unwrap(), "Test", false).await;
    for answer in answered.all {
        let case = EvalCase::new("Test").answered(answer);
        let evaluation = AgentEvaluation::new([case]).check(has_skill_tools());
        assert_eq!(evaluation.run().await.unwrap()[0].passed(), 1);
    }
    assert_eq!(client.calls(), 1);
    assert_eq!(runs.load(Ordering::Relaxed), 1);
}
