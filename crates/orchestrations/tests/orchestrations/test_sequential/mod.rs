//! `test_sequential.py`

mod checkpoints;
mod conversation;
mod request_info;

use agent_framework_core::telemetry::{feature_token, features};
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message, Role};
use agent_framework_core::{AgentExt as _, Environment, Settings};
use agent_framework_orchestrations::{Participant, SequentialBuilder};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{AgentExecutorResponse, Context, Executor, GraphProblem};
use futures_util::StreamExt as _;

use crate::common::{done, echo, outputs, pairs, streamed};
use crate::helpers::is_idle;

fn two() -> SequentialBuilder {
    SequentialBuilder::new([echo("A1"), echo("A2")])
}

#[test]
fn test_sequential_builder_does_not_mark_custom_workflow() {
    SequentialBuilder::new([echo("echo")]).build().unwrap();
    let settings = Settings::new("").with_environment(Environment::empty());
    let token = feature_token(&settings).unwrap();
    let mask = token.split_once('.').unwrap().1;
    let mask = u128::from_str_radix(mask, 16).unwrap();
    assert_ne!(mask & (1 << features::ORCHESTRATION_SEQUENTIAL), 0);
    let custom_workflow = 2;
    assert_eq!(mask & (1 << custom_workflow), 0);
}

#[test]
fn test_sequential_builder_rejects_empty_participants() {
    let error = SequentialBuilder::new([] as [Participant; 0]).build();
    let error = error.unwrap_err();
    assert_eq!(error.message(), "participants cannot be empty");
}

#[test]
fn test_sequential_builder_uses_stable_default_and_custom_name() {
    let builder = SequentialBuilder::new([echo("echo")]);
    assert_eq!(builder.build().unwrap().name(), "Sequential");
    let named = builder.name("custom-sequential").build().unwrap();
    assert_eq!(named.name(), "custom-sequential");
}

/// An executor that does not take the answer of an agent.
#[test]
fn test_sequential_builder_validation_rejects_invalid_executor() {
    let take = |_: Vec<String>, _: Context<Vec<Message>>| async { Ok(()) };
    let invalid = Executor::function("invalid", take).unwrap();
    let participants = [Participant::from(echo("A1")), Participant::from(invalid)];
    let error = SequentialBuilder::new(participants).build().unwrap_err();
    let problem = error.detail::<GraphProblem>().unwrap();
    assert_eq!(problem.kind(), "TYPE_COMPATIBILITY");
}

#[tokio::test]
async fn test_sequential_streaming_yields_only_last_agent_updates() {
    let workflow = two().build().unwrap();
    let events = streamed(workflow.run("hello sequential".to_owned())).await;
    assert!(is_idle(&events));
    let parts = events.iter().filter(|event| event.name() == "output");
    for part in parts {
        assert!(part.output::<AgentResponseUpdate>().is_some());
    }
    assert_eq!(outputs(&events), pairs(&[("A2", "A2 reply")]));
}

#[tokio::test]
async fn test_sequential_non_streaming_yields_only_last_agent_response() {
    let workflow = two().build().unwrap();
    let result = done(workflow.run("hello sequential".to_owned())).await;
    assert_eq!(result.output_values().len(), 1);
    let answers = result.outputs::<AgentResponse>();
    let messages = &answers[0].messages;
    assert!(messages.iter().all(|one| one.role == Role::ASSISTANT));
    assert_eq!(answers[0].text(), "A2 reply");
}

#[tokio::test]
async fn test_sequential_as_agent_returns_only_last_agent_response() {
    let agent = two().build().unwrap().as_agent().build().unwrap();
    let answer = in_time(agent.run("hello as_agent")).await.unwrap();
    assert_eq!(answer.text(), "A2 reply");
}

#[tokio::test]
async fn test_sequential_as_agent_streaming_keeps_one_message_per_agent() {
    let agent = || {
        let workflow = two().output_from_all().build().unwrap();
        workflow.as_agent().build().unwrap()
    };
    let texts = |answer: &AgentResponse| -> Vec<String> {
        answer.messages.iter().map(Message::text).collect()
    };
    let whole = in_time(agent().run("hello")).await.unwrap();
    assert_eq!(texts(&whole), ["A1 reply", "A2 reply"]);

    let agent = agent();
    let mut stream = agent.run("hello").stream();
    while let Some(update) = in_time(stream.next()).await {
        update.unwrap();
    }
    let streamed = in_time(stream.finish()).await.unwrap();
    assert_eq!(texts(&streamed), ["A1 reply", "A2 reply"]);
    let names = streamed.messages.iter();
    let names: Vec<_> = names.map(|one| one.author_name.as_deref()).collect();
    assert_eq!(names, [Some("A1"), Some("A2")]);
}

/// The last executor makes a summary of the whole conversation.
#[tokio::test]
async fn test_sequential_with_custom_executor_summary() {
    type Out = Context<(), AgentResponse>;
    let summarize = |answer: AgentExecutorResponse, ctx: Out| async move {
        let count = |role: Role| {
            let all = answer.full_conversation.iter();
            all.filter(|one| one.role == role).count()
        };
        let (users, agents) = (count(Role::USER), count(Role::ASSISTANT));
        let text = format!("Summary of users:{users} agents:{agents}");
        ctx.output(AgentResponse::from(Message::assistant(text)));
        Ok(())
    };
    let summarizer = Executor::function("summarizer", summarize).unwrap();
    let participants = [Participant::from(echo("A1")), Participant::from(summarizer)];
    let workflow = SequentialBuilder::new(participants).build().unwrap();
    let result = done(workflow.run("topic X".to_owned())).await;
    let answers = result.outputs::<AgentResponse>();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].messages.len(), 1);
    assert_eq!(answers[0].messages[0].role, Role::ASSISTANT);
    assert_eq!(answers[0].text(), "Summary of users:1 agents:1");
}

/// One builder makes several workflows with the same participants.
#[tokio::test]
async fn test_sequential_builder_reusable_after_build_with_participants() {
    let (one, two) = (echo("A1"), echo("A2"));
    let builder = SequentialBuilder::new([&one, &two]);
    for _ in 0..2 {
        let workflow = builder.build().unwrap();
        let result = done(workflow.run("hello".to_owned())).await;
        assert_eq!(outputs(result.events()), pairs(&[("A2", "A2 reply")]));
    }
    let expected = vec![vec!["hello", "A1 reply"]; 2];
    assert_eq!(two.inputs(), expected);
}
