//! What an agent sees of the agent before it.

use std::sync::Arc;

use agent_framework_core::types::{Message, Role};
use agent_framework_workflows::{AgentExecutor, WorkflowBuilder};

use crate::agents::{FakeAgent, lines, said};
use crate::helpers::{done, streamed};

type Change = fn(AgentExecutor) -> AgentExecutor;

/// Runs three agents one after the other, and gives the messages that the second and the third one got.
async fn seen(change: Change) -> [Vec<(String, String)>; 2] {
    let first = FakeAgent::saying("first", "First", "first reply");
    let second = FakeAgent::saying("second", "Second", "second reply");
    let third = FakeAgent::saying("third", "Third", "third reply");
    let executor = |agent: &Arc<FakeAgent>, id: &str| {
        let agent: Arc<FakeAgent> = Arc::clone(agent);
        AgentExecutor::new(agent).id(id)
    };
    let a = executor(&first, "exec_a").build().unwrap();
    let b = change(executor(&second, "exec_b")).build().unwrap();
    let c = executor(&third, "exec_c").build().unwrap();
    let workflow = WorkflowBuilder::new(&a)
        .chain([&a, &b, &c])
        .build()
        .unwrap();
    let run = workflow.run("hello".to_owned());
    streamed(run).await;
    [lines(&second.last_input()), lines(&third.last_input())]
}

#[tokio::test]
async fn test_context_mode_custom_with_filter_succeeds() {
    let [seen, _] =
        seen(|agent| agent.filter(|mut messages| messages.split_off(messages.len() - 1))).await;
    assert_eq!(seen, said(&[("assistant", "first reply")]));
}

const FULL: &[(&str, &str)] = &[("user", "hello"), ("assistant", "first reply")];

#[tokio::test]
async fn test_context_mode_defaults_to_full() {
    let [seen, _] = seen(|agent| agent).await;
    assert_eq!(seen, said(FULL));
}

#[tokio::test]
async fn test_from_response_context_mode_full_passes_full_conversation() {
    let [second, third] = seen(|agent| agent).await;
    assert_eq!(second, said(FULL));
    let all = [FULL, &[("assistant", "second reply")]].concat();
    assert_eq!(third, said(&all));
}

#[tokio::test]
async fn test_from_response_context_mode_last_agent_passes_only_agent_messages() {
    let [seen, _] = seen(AgentExecutor::last_answer_only).await;
    assert_eq!(seen, said(&[("assistant", "first reply")]));
}

#[tokio::test]
async fn test_from_response_context_mode_custom_uses_filter() {
    let [seen, _] = seen(|agent| {
        agent.filter(|messages: Vec<Message>| {
            let messages = messages.into_iter();
            messages.filter(|one| one.role == Role::USER).collect()
        })
    })
    .await;
    assert_eq!(seen, said(&[("user", "hello")]));
}

#[tokio::test]
async fn test_ensure_trailing_user_turn_defaults_to_false() {
    let [seen, _] = seen(|agent| agent).await;
    assert_eq!(seen.last().unwrap().0, "assistant");
}

#[tokio::test]
async fn test_from_response_without_ensure_trailing_user_turn_still_ends_on_assistant() {
    let [seen, _] = seen(|agent| agent).await;
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].0, "assistant");
}

#[tokio::test]
async fn test_from_response_ensure_trailing_user_turn_end_to_end_full_mode() {
    let [seen, _] = seen(AgentExecutor::user_turn_last).await;
    let all = [FULL, &[("user", "please continue.")]].concat();
    assert_eq!(seen, said(&all));
}

#[tokio::test]
async fn test_synthetic_turn_does_not_leak_to_third_agent() {
    let [_, third] = seen(AgentExecutor::user_turn_last).await;
    let all = [FULL, &[("assistant", "second reply")]].concat();
    assert_eq!(third, said(&all));
}

/// Gives an agent these messages, and returns what it got and what the executor keeps for the next run.
async fn input_of(change: Change, messages: &[(&str, &str)]) -> (Vec<(String, String)>, usize) {
    let agent = FakeAgent::saying("a", "A", "ok");
    let shared: Arc<FakeAgent> = Arc::clone(&agent);
    let executor = change(AgentExecutor::new(shared)).build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).build().unwrap();
    let messages: Vec<Message> = messages
        .iter()
        .map(|(role, text)| Message::new((*role).to_owned().into(), vec![(*text).into()]))
        .collect();
    done(workflow.run(messages)).await;
    let state = executor.save_state().await.unwrap().unwrap();
    let conversation = state["full_conversation"].as_array().unwrap().len();
    (lines(&agent.last_input()), conversation)
}

const ANSWERED: &[(&str, &str)] = &[("user", "go"), ("assistant", "W-OK")];

#[tokio::test]
async fn test_build_invocation_messages_noop_when_flag_disabled() {
    let (input, kept) = input_of(|agent| agent, ANSWERED).await;
    assert_eq!(input, said(ANSWERED));
    assert_eq!(kept, 3);
}

#[tokio::test]
async fn test_build_invocation_messages_noop_when_cache_not_assistant_ending() {
    let messages = [ANSWERED, &[("user", "continue")]].concat();
    let (input, kept) = input_of(AgentExecutor::user_turn_last, &messages).await;
    assert_eq!(input, said(&messages));
    assert_eq!(kept, 4);
}

#[tokio::test]
async fn test_build_invocation_messages_appends_synthetic_user_turn_when_enabled() {
    let (input, kept) = input_of(AgentExecutor::user_turn_last, ANSWERED).await;
    let all = [ANSWERED, &[("user", "please continue.")]].concat();
    assert_eq!(input, said(&all));
    // The added turn is not in the conversation: the two messages and the answer.
    assert_eq!(kept, 3);
}

#[tokio::test]
async fn test_build_invocation_messages_noop_when_cache_empty() {
    let (input, kept) = input_of(AgentExecutor::user_turn_last, &[]).await;
    assert_eq!(input, []);
    assert_eq!(kept, 1);
}
