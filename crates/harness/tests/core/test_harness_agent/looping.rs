//! The loop around the agent.

use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::{AgentResponseUpdate, Message, Role};
use agent_framework_harness::looping::{Decision, LoopRound};
use agent_framework_harness::{AgentLoop, ToolApproval};

use crate::harness::{Count, talk};
use crate::talk::{Talk, approvals, empty_call, guarded};

/// A condition that wants this many more rounds.
fn more(rounds: u32) -> impl Fn(&LoopRound) -> Decision + Clone + Send + Sync + 'static {
    move |round| {
        if round.number <= rounds {
            Decision::go_on()
        } else {
            Decision::stop()
        }
    }
}

/// How often the model was asked for one input.
async fn rounds(talk: &Talk) -> usize {
    talk.goes("Hello").await;
    talk.client.calls()
}

#[tokio::test]
async fn test_create_harness_agent_no_loop_by_default() {
    assert_eq!(rounds(&talk(|harness| harness)).await, 1);
}

#[tokio::test]
async fn test_create_harness_agent_wires_loop_when_should_continue_given() {
    let talk = talk(|harness| harness.agent_loop(AgentLoop::new(more(1))));
    assert_eq!(rounds(&talk).await, 2);
}

/// A call that a rule allows is a run of its own inside of one round, and an open question ends the loop.
#[tokio::test]
async fn test_create_harness_agent_loop_outermost_of_tool_approval_and_user_middleware() {
    let inner = Count::default();
    let own = MiddlewareSet::new().with_agent(inner.clone());
    let talk = talk(|harness| {
        let approvals = ToolApproval::new().approve_if(|call| call.name == "read");
        let harness = harness
            .agent_loop(AgentLoop::new(more(9)))
            .approvals(approvals);
        let tools = [guarded("read", "ok"), guarded("write", "ok")];
        harness.agent(|agent| agent.tools(tools).middleware(own))
    });
    talk.calls([empty_call("1", "read")]).says("first round");
    talk.calls([empty_call("2", "write")]);
    let played = talk.run("Go").await;
    assert_eq!(approvals(&played).len(), 1);
    assert_eq!(inner.get(), 3);
}

#[tokio::test]
async fn test_create_harness_agent_forwards_next_message_to_loop() {
    let agent_loop = AgentLoop::new(more(1)).next_input(|_| Some("keep going"));
    let talk = talk(|harness| harness.agent_loop(agent_loop));
    talk.goes("Hello").await;
    assert_eq!(talk.last_request().last().unwrap().text(), "keep going");
}

#[tokio::test]
async fn test_create_harness_agent_loop_return_final_only() {
    for (only_last, is_streamed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut agent_loop = AgentLoop::new(more(1)).next_input(|_| Some("Please continue."));
        if only_last {
            agent_loop = agent_loop.only_last_answer();
        }
        let talk = talk(|harness| harness.agent_loop(agent_loop)).streamed(is_streamed);
        talk.says("Hello").says("Hello");
        let played = talk.run("Hello").await;
        if is_streamed {
            let of = |role: Role, text: &str| {
                let updates = played.updates.iter();
                let is_so = |update: &&AgentResponseUpdate| {
                    update.role == Some(role.clone()) && update.text() == text
                };
                updates.filter(is_so).count()
            };
            assert_eq!(of(Role::USER, "Please continue."), 1);
            assert_eq!(of(Role::ASSISTANT, "Hello"), 2);
        }
        let only_last = only_last || is_streamed;
        let answer = played.response();
        let said = |message: &&Message| message.role == Role::ASSISTANT;
        let answers = answer.messages.iter().filter(said).count();
        assert_eq!(answers, if only_last { 1 } else { 2 });
        assert_eq!(answer.text().contains("Please continue."), !only_last);
    }
}

#[tokio::test]
async fn test_create_harness_agent_uses_default_max_iterations_when_omitted() {
    let talk = talk(|harness| harness.agent_loop(AgentLoop::new(more(1000))));
    assert_eq!(rounds(&talk).await, 10);
}

#[tokio::test]
async fn test_create_harness_agent_forwards_max_iterations_to_loop() {
    let limited = AgentLoop::new(more(20)).max_rounds(3);
    let limited = talk(|harness| harness.agent_loop(limited));
    assert_eq!(rounds(&limited).await, 3);
    let free = AgentLoop::new(more(20)).max_rounds(None);
    let free = talk(|harness| harness.agent_loop(free));
    assert_eq!(rounds(&free).await, 21);
}
