//! A surface is a tool call, so the limits of a run count for it.

use std::num::NonZeroU32;

use agent_framework_agent::ChatAgent;
use agent_framework_core::{RunLimits, ToolMode};
use agent_framework_testkit::tool;

use super::*;
use crate::support::{Ran, messages_of};

/// The model wants a search and a surface in each turn.
fn restless(turns: usize) -> FakeClient {
    let turn = |number: usize| {
        let search = call("search", &format!("search-{number}"), "{}");
        let surface = call(
            "generate_a2ui",
            &format!("generate-{number}"),
            json!({"intent": "create"}),
        );
        reply(&[json!([search, surface])])
    };
    FakeClient::new((1..=turns).map(turn)).with_final(says("Done."))
}

fn limited(planner: &FakeClient, tools: impl IntoTools, limits: RunLimits) -> A2uiAgent {
    let agent = ChatAgent::builder(planner.clone()).tools(tools);
    let agent = agent.tool_loop(|config| config.limits = limits);
    A2uiAgent::new(Arc::new(agent.build().unwrap()), a2ui(&designer(&card())))
}

fn tool_calls(limit: u32) -> RunLimits {
    RunLimits::default().with_tool_calls(NonZeroU32::new(limit).unwrap())
}

/// The surfaces that came to their end.
fn surfaces(kinds: &[Value]) -> usize {
    let is_surface = |kind: &&Value| {
        let text = kind[2].as_str().unwrap_or_default();
        kind[0] == "result" && text.contains("a2ui_operations")
    };
    kinds.iter().filter(is_surface).count()
}

fn is_without_tools(client: &FakeClient, place: usize) -> bool {
    let choice = client.requests()[place].options.tool_choice.clone();
    choice.is_some_and(|choice| choice.mode() == ToolMode::None)
}

#[tokio::test]
async fn test_streaming_loop_ends_when_planner_stops_requesting() {
    let planner = planner();
    drive(&agent(&planner, &designer(&card()))).await;
    assert_eq!(planner.calls(), 2);
    assert!(!is_without_tools(&planner, 1));
}

/// After eight turns with surfaces the model must answer.
#[tokio::test]
async fn test_streaming_closing_turn_withholds_generate_tool_at_round_cap() {
    let turns = (0..12).map(|_| wants("g", json!({})));
    let planner = FakeClient::new(turns).with_final(says("Done."));
    drive(&agent(&planner, &designer(&card()))).await;
    assert_eq!(planner.calls(), 9);
    assert!((0..8).all(|place| tools_in(&planner, place) == ["generate_a2ui"]));
    assert_eq!(tools_in(&planner, 8), [""; 0]);
}

/// With an exact limit no surface starts above it. Such a call gets a result that says so.
#[tokio::test]
async fn test_core_a2ui_shares_call_budget_with_surface_generation() {
    for (limit, searches, expected) in [(1, 1, 0), (3, 2, 1)] {
        let ran = Ran::new();
        let planner = restless(5);
        let search = ran.free("search", &[], "Search completed");
        let kinds = drive(&limited(&planner, search, tool_calls(limit).exact())).await;
        assert_eq!(ran.all(), vec!["search"; searches], "limit {limit}");
        assert_eq!(surfaces(&kinds), expected, "limit {limit}");
        let results = kinds.iter().filter(|kind| kind[0] == "result");
        let results = results.filter(|kind| kind[1].as_str().unwrap().starts_with("search-"));
        assert_eq!(results.count(), searches);
    }
}

#[tokio::test]
async fn test_mixed_batch_honors_max_function_calls_budget_across_rounds() {
    let ran = Ran::new();
    let planner = restless(6);
    let search = ran.free("search", &[], "found");
    drive(&limited(&planner, search, tool_calls(4))).await;
    assert_eq!(ran.all().len(), 2);
}

#[tokio::test]
async fn test_generate_only_planner_honors_call_budget_then_narrates() {
    let turns = (0..3).map(|_| wants("g1", json!({"intent": "create"})));
    let planner = FakeClient::new(turns).with_final(says("Done."));
    let kinds = drive(&limited(&planner, NO_TOOLS, tool_calls(1))).await;
    assert_eq!(surfaces(&kinds), 1);
    assert_eq!(planner.calls(), 2);
    assert!(is_without_tools(&planner, 1));
    // The model sees the surface about which it talks.
    let seen = messages_of(&planner.requests()[1]);
    let contents = crate::support::contents_in(&seen);
    let kinds: Vec<_> = items(&contents)
        .map(|it| it["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["text", "function_call", "function_result"]);
}

#[tokio::test]
async fn test_generate_only_planner_honors_max_iterations() {
    let turns = (0..3).map(|_| wants("g1", json!({"intent": "create"})));
    let planner = FakeClient::new(turns).with_final(says("Done."));
    let limits = RunLimits::default().with_model_calls(1);
    let kinds = drive(&limited(&planner, NO_TOOLS, limits)).await;
    assert_eq!(surfaces(&kinds), 1);
}

#[tokio::test]
async fn test_final_narration_turn_forces_tools_off() {
    let turns = (0..3).map(|_| wants("g1", json!({"intent": "create"})));
    let planner = FakeClient::new(turns).with_final(says("Done."));
    let limits = RunLimits::default().with_model_calls(1);
    drive(&limited(&planner, NO_TOOLS, limits)).await;
    assert_eq!(planner.calls(), 2);
    assert!(is_without_tools(&planner, 1));
}

/// Without the loop, nobody runs a tool, and no result is made up.
#[tokio::test]
async fn test_mixed_batch_skips_server_tool_when_invocation_disabled() {
    let search = tool("search", &[], |_| panic!("no tool runs"));
    let planner = restless(1);
    let agent = ChatAgent::builder(planner.clone()).tools(search);
    let agent = agent.tool_loop(|config| config.is_enabled = false);
    let designer = designer(&card());
    let agent = A2uiAgent::new(Arc::new(agent.build().unwrap()), a2ui(&designer));
    let kinds = drive(&agent).await;
    assert!(kinds.iter().all(|kind| kind[0] == "call"), "{kinds:?}");
    assert_eq!((planner.calls(), designer.calls()), (1, 0));
}
