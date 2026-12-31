//! Why a loop ended.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, Content, JsonMap, Role,
};
use agent_framework_core::{AgentContext, AgentStream, ChatRequest, Halt, MiddlewareSet, from_fn};
use agent_framework_harness::looping::{AgentLoop, Decision, EXIT_REASON, Judge, LoopRound};
use agent_framework_testkit::{FakeClient, Reply, say};
use serde_json::{Value, json};

use super::{alone, always, looping};
use crate::talk::Talk;

fn properties(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

/// A model, or a loop inside of the agent, that gives a reason of its own.
fn stale(text: &str) -> ChatResponse {
    let mut answer = say(text);
    answer.additional_properties = properties(json!({EXIT_REASON: "stale_reason"}));
    answer
}

/// An agent whose model always gives a reason of its own.
fn stale_talk(agent_loop: AgentLoop, is_streamed: bool) -> Talk {
    let talk = looping(agent_loop, &[]).streamed(is_streamed);
    for _ in 0..5 {
        talk.then(Reply::decide(|_: &ChatRequest| stale("working")));
    }
    talk
}

async fn reason(talk: &Talk) -> Option<Value> {
    let played = alone(talk, "task").await;
    let properties = &played.response().additional_properties;
    properties.get(EXIT_REASON).cloned()
}

async fn check_cap(is_streamed: bool) {
    let talk = looping(AgentLoop::new(always).max_rounds(2), &[]).streamed(is_streamed);
    assert_eq!(reason(&talk).await, Some(json!("iteration_cap_reached")));
    assert_eq!(talk.client.calls(), 2);
}

#[tokio::test]
async fn test_loop_sets_iteration_cap_reason_in_additional_properties() {
    check_cap(false).await;
}

#[tokio::test]
async fn test_loop_sets_iteration_cap_reason_streaming() {
    check_cap(true).await;
}

async fn check_stale_cap(is_streamed: bool) {
    let talk = stale_talk(AgentLoop::new(always).max_rounds(2), is_streamed);
    assert_eq!(reason(&talk).await, Some(json!("iteration_cap_reached")));
    assert_eq!(talk.client.calls(), 2);
}

#[tokio::test]
async fn test_loop_cap_overwrites_pre_existing_exit_reason() {
    check_stale_cap(false).await;
}

#[tokio::test]
async fn test_loop_cap_overwrites_pre_existing_exit_reason_streaming() {
    check_stale_cap(true).await;
}

const DONE: &str = r#"{"answered": true, "reasoning": "done"}"#;
const MORE: &str = r#"{"answered": false, "reasoning": "needs more"}"#;

/// A loop with a judge that says this.
fn judged(verdicts: &[&str]) -> (FakeClient, AgentLoop) {
    let client = FakeClient::new(verdicts.iter().copied().map(say));
    let judge = Judge::new(client.clone());
    (client, AgentLoop::judged_by(judge))
}

async fn check_completed(is_streamed: bool) {
    let talk = looping(judged(&[DONE]).1, &["The task is fully complete."]);
    let talk = talk.streamed(is_streamed);
    assert_eq!(reason(&talk).await, Some(json!("completed")));
}

#[tokio::test]
async fn test_judge_sets_completed_in_additional_properties() {
    check_completed(false).await;
}

#[tokio::test]
async fn test_judge_sets_completed_in_additional_properties_streaming() {
    check_completed(true).await;
}

#[tokio::test]
async fn test_judge_sets_completed_only_once_answered() {
    let (_, agent_loop) = judged(&[MORE, DONE]);
    let talk = looping(agent_loop, &["Still working...", "Now done."]);
    assert_eq!(reason(&talk).await, Some(json!("completed")));
    assert_eq!(talk.client.calls(), 2);
}

#[tokio::test]
async fn test_judge_is_skipped_when_cap_fires() {
    for is_streamed in [false, true] {
        let (judge, agent_loop) = judged(&[MORE, MORE]);
        let talk = looping(agent_loop.max_rounds(2), &[]).streamed(is_streamed);
        assert_eq!(reason(&talk).await, Some(json!("iteration_cap_reached")));
        assert_eq!(judge.calls(), 1);
    }
}

#[tokio::test]
async fn test_stale_inner_exit_reason_is_cleared_before_outer_evaluation() {
    let talk = stale_talk(judged(&[DONE]).1, false);
    assert_eq!(reason(&talk).await, Some(json!("completed")));
}

#[tokio::test]
async fn test_stale_inner_exit_reason_is_cleared_when_loop_stops_without_reason() {
    for is_streamed in [false, true] {
        let agent_loop = AgentLoop::new(|_: &LoopRound| false);
        let talk = stale_talk(agent_loop, is_streamed);
        assert_eq!(reason(&talk).await, None);
    }
}

#[tokio::test]
async fn test_loop_clears_stale_exit_reason_when_stream_terminates_before_finalizing() {
    let ends = from_fn(|context: &mut AgentContext, _| {
        Box::pin(async move {
            let own = properties(json!({EXIT_REASON: "completed", "other_metadata": true}));
            let mut update = AgentResponseUpdate::new(vec![Content::text("partial answer")]);
            update.role = Some(Role::ASSISTANT);
            update.additional_properties = Some(own);
            let updates = futures_util::stream::iter([Ok(update)]);
            let finish = |updates| AgentResponse::from_updates(updates);
            context.reply = Some(AgentStream::from_updates(updates, finish));
            Err(Halt::Stop)
        })
    });
    let middleware = MiddlewareSet::new()
        .with_agent(AgentLoop::new(always))
        .with_agent(ends);
    let talk = Talk::build(|agent| agent.middleware(middleware)).streamed(true);
    let played = alone(&talk, "task").await;
    let first = played.updates[0].contents[0].as_text();
    assert_eq!(first, Some("partial answer"));
    let expected = properties(json!({"other_metadata": true}));
    assert_eq!(played.response().additional_properties, expected);
}

/// A condition cannot change the answer itself, so it gives the properties with its decision.
#[tokio::test]
async fn test_loop_preserves_metadata_written_by_should_continue() {
    for is_streamed in [false, true] {
        let agent_loop = AgentLoop::new(|round: &LoopRound| {
            let stale = round.answer.additional_properties.get(EXIT_REASON);
            assert_eq!(stale, None);
            let review = json!({"iteration": round.number});
            if round.number == 1 {
                let more = Decision::go_on().with_property("first_pass", true);
                return more.with_property("review", review);
            }
            Decision::stop()
                .with_property("review", review)
                .because("need_input")
        });
        let talk = stale_talk(agent_loop.max_rounds(3), is_streamed);
        let played = alone(&talk, "task").await;
        assert_eq!(talk.client.calls(), 2);
        let found = &played.response().additional_properties;
        assert_eq!(found["review"], json!({"iteration": 2}));
        assert_eq!(found[EXIT_REASON], "need_input");
        if !is_streamed {
            assert_eq!(found["first_pass"], true);
        }
    }
}
