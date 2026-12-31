//! The tokens and the limits of a run with automatic approvals.

use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::{ChatResponse, UsageDetails};
use agent_framework_testkit::{AgentPlayed, answer, say};

use crate::talk::{Talk, empty_call, guarded};

/// The tokens of the answer with this number.
fn usage(number: i64) -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, number)
        .with(UsageDetails::OUTPUT, number * 10)
        .with(UsageDetails::TOTAL, number * 11)
}

fn counted(mut response: ChatResponse, number: i64) -> ChatResponse {
    response.usage_details = Some(usage(number));
    response
}

/// A model that calls the tool in each of its answers, and an agent with a limit of calls of the model.
fn for_ever(limit: Option<u32>, answers: i64) -> Talk {
    let talk = Talk::build(|agent| {
        let approval = super::rules::allows(&["load"]);
        let middleware = MiddlewareSet::new().with_agent(approval);
        let agent = agent.tools(guarded("load", "x")).middleware(middleware);
        agent.tool_loop(|config| {
            if let Some(limit) = limit {
                config.limits.model_calls = limit;
            }
        })
    });
    for number in 1..=answers {
        let id = format!("call{number}");
        let calls = answer(vec![empty_call(&id, "load")]);
        talk.then(counted(calls, number));
    }
    talk
}

fn check(played: &AgentPlayed, sum: i64) {
    assert_eq!(played.response().usage_details, Some(usage(sum)));
}

#[tokio::test]
async fn run_async_no_cap_configured_uses_default_max_auto_approval_iterations_async() {
    let talk = for_ever(None, 60);
    talk.goes("Hi").await;
    assert_eq!(talk.client.calls(), 41);
}

/// Two calls, and then the answer.
async fn two_rounds(is_streamed: bool) {
    let talk = for_ever(None, 2).streamed(is_streamed);
    talk.then(counted(say("done"), 3));
    let played = talk.run("Hi").await;
    assert_eq!(played.response().text(), "done");
    check(&played, 1 + 2 + 3);
}

#[tokio::test]
async fn run_async_auto_approval_loop_aggregates_usage_across_invocations_async() {
    two_rounds(false).await;
}

#[tokio::test]
async fn run_streaming_async_auto_approval_loop_surfaces_usage_from_every_invocation_async() {
    two_rounds(true).await;
}

async fn stops_at_limit(is_streamed: bool) {
    let talk = for_ever(Some(3), 3).streamed(is_streamed);
    // At the limit the model gives a last answer without tools.
    let last = counted(say("stopped"), 4);
    drop(talk.client.clone().with_final(last));
    let played = talk.run("Hi").await;
    assert_eq!(talk.client.calls(), 4);
    check(&played, 1 + 2 + 3 + 4);
}

#[tokio::test]
async fn run_async_stops_at_iteration_cap_aggregates_usage_across_every_turn_async() {
    stops_at_limit(false).await;
}

#[tokio::test]
async fn run_streaming_async_stops_at_iteration_cap_aggregates_usage_across_every_turn_async() {
    stops_at_limit(true).await;
}
