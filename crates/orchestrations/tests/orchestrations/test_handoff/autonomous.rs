//! Agents that go on without a person.

use agent_framework_orchestrations::{AutonomousMode, HandoffBuilder};

use super::{agent, asked, mock, model, user_question};
use crate::common::{outputs, streamed};
use crate::helpers::is_idle;

#[tokio::test]
async fn test_autonomous_mode_yields_output_without_user_request() {
    let triage = mock("triage", Some("specialist"));
    let specialist = mock("specialist", None);
    let builder = HandoffBuilder::new([&triage, &specialist]).start_agent(&triage);
    let builder = builder.termination_condition(|messages| messages.len() >= 4);
    let mode = AutonomousMode::new().only([&specialist]);
    let builder = builder.autonomous_mode(mode.turn_limit_of(&specialist, 1));
    let events = streamed(
        builder
            .build()
            .unwrap()
            .run("Package arrived broken".to_owned()),
    )
    .await;
    assert!(asked(&events).is_empty() && is_idle(&events));
    let said = ("specialist".to_owned(), "specialist reply".to_owned());
    assert!(outputs(&events).contains(&said));
}

#[tokio::test]
async fn test_autonomous_mode_resumes_user_input_on_turn_limit() {
    let triage = mock("triage", Some("worker"));
    let client = model("worker", None);
    let worker = agent(&client, "worker");
    let builder = HandoffBuilder::new([&triage, &worker]).start_agent(&triage);
    let mode = AutonomousMode::new().only([&worker]);
    let builder = builder.autonomous_mode(mode.turn_limit_of(&worker, 2));
    let events = streamed(builder.build().unwrap().run("Start".to_owned())).await;
    assert_eq!(&*user_question(&events).0.source_executor_id, "worker");
    assert_eq!(client.calls(), 3);
}

#[tokio::test]
async fn test_autonomous_mode_zero_turn_limit_returns_control_immediately() {
    let triage = mock("triage", Some("worker"));
    let client = model("worker", None);
    let worker = agent(&client, "worker");
    let builder = HandoffBuilder::new([&triage, &worker]).start_agent(&triage);
    let mode = AutonomousMode::new().only([&worker]);
    let builder = builder.autonomous_mode(mode.turn_limit_of(&worker, 0));
    let events = streamed(builder.build().unwrap().run("Start".to_owned())).await;
    assert_eq!(&*user_question(&events).0.source_executor_id, "worker");
    assert_eq!(client.calls(), 1);
}
