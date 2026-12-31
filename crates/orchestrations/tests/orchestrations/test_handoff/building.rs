//! The settings, and the names of the tools.

use agent_framework_agent::ChatAgent;
use agent_framework_core::Tool;
use agent_framework_orchestrations::{HandoffBuilder, handoff_tool_name};
use agent_framework_testkit::FakeClient;

use super::{agent, mock, steps_of};
use crate::common::streamed;
use crate::helpers::ids;

fn problem(builder: &HandoffBuilder) -> String {
    builder.build().unwrap_err().message().to_owned()
}

#[test]
fn test_build_fails_without_start_agent() {
    let builder = HandoffBuilder::new([mock("triage", None), mock("specialist", None)]);
    let expected = "Must call start_agent(...) before building the workflow.";
    assert_eq!(problem(&builder), expected);
}

#[test]
fn test_build_fails_without_participants() {
    let builder = HandoffBuilder::new([] as [ChatAgent; 0]);
    assert_eq!(problem(&builder), "participants cannot be empty");
}

#[test]
fn test_handoff_tool_name_uses_only_valid_tool_name_characters() {
    for (target, expected) in [
        ("refund_agent", "handoff_to_refund_agent"),
        ("order-status", "handoff_to_order-status"),
        ("Billing Agent", "handoff_to_Billing_Agent"),
        ("support.v2", "handoff_to_support_v2"),
    ] {
        assert_eq!(handoff_tool_name(target), expected);
    }
}

#[test]
fn test_handoff_tool_name_stays_within_provider_length_limit() {
    let long = "customer_billing_and_refund_escalation_specialist_for_enterprise_accounts";
    let name = handoff_tool_name(long);
    assert_eq!(name.len(), 64);
    assert!(format!("handoff_to_{long}").starts_with(&name));
}

#[test]
fn test_handoff_builder_rejects_long_targets_with_the_same_tool_name() {
    let prefix = "customer_billing_and_refund_escalation_specialist_for_enterprise";
    let triage = mock("triage", None);
    let first = mock(&format!("{prefix}_north"), None);
    let second = mock(&format!("{prefix}_south"), None);
    let builder = HandoffBuilder::new([&triage, &first, &second]).start_agent(&triage);
    assert!(problem(&builder).contains("conflicts with existing tool"));
}

#[test]
fn test_handoff_builder_rejects_targets_with_the_same_tool_name() {
    let triage = mock("triage", None);
    let (one, two) = (mock("Billing Agent", None), mock("Billing_Agent", None));
    let builder = HandoffBuilder::new([&triage, &one, &two]).start_agent(&triage);
    assert!(problem(&builder).contains("handoff_to_Billing_Agent"));
}

#[tokio::test]
async fn test_handoff_between_agents_with_spaces_in_names() {
    let desk = steps_of("Triage Desk", [Some("Billing Agent")]);
    let billing = steps_of("Billing Agent", [None]);
    let triage = agent(&desk, "Triage Desk");
    let builder = HandoffBuilder::new([&triage, &agent(&billing, "Billing Agent")]);
    let workflow = builder.start_agent(&triage).build().unwrap();
    streamed(workflow.run("I was charged twice".to_owned())).await;
    let tools = &desk.requests()[0].options.tools;
    let names: Vec<&str> = tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["handoff_to_Billing_Agent"]);
    assert_eq!(billing.calls(), 1);
}

#[test]
fn test_handoff_builder_accepts_all_instances_in_add_handoff() {
    let triage = mock("triage", Some("specialist_a"));
    let (one, two) = (mock("specialist_a", None), mock("specialist_b", None));
    let builder = HandoffBuilder::new([&triage, &one, &two]).start_agent(&triage);
    let workflow = builder.handoff(&triage, [&one, &two]).build().unwrap();
    let all = ["specialist_a", "specialist_b", "triage"];
    assert_eq!(ids(workflow.output_executors()), all);
}

#[test]
fn test_handoff_builder_rejects_agents_without_per_service_call_history_persistence() {
    let without = ChatAgent::builder(FakeClient::default()).name("no_flag");
    let without = without.build().unwrap();
    let with = mock("has_flag", None);
    let builder = HandoffBuilder::new([&without, &with]).start_agent(&with);
    let problem = problem(&builder);
    assert!(problem.contains("save_each_call"), "{problem}");
    assert!(problem.contains("no_flag") && !problem.contains("has_flag"));
}
