//! A surface beside other tools in one answer of the model.

use agent_framework_ag_ui::AgUiAgent;
use agent_framework_core::Tool;
use agent_framework_testkit::{failing_tool, tool};

use super::*;
use crate::support::{Ran, messages_of, of_type, play};

/// The model wants this tool and a surface at the same time.
fn with_surface(name: &str, call_id: &str, arguments: Value) -> FakeClient {
    let surface = call("generate_a2ui", "g1", json!({"intent": "create"}));
    let both = reply(&[json!([call(name, call_id, arguments), surface])]);
    FakeClient::new([both, says("Done.")])
}

fn search(ran: &Ran) -> Tool {
    ran.free("search", &["query"], "Ritz near")
}

/// The tool comes with the request.
#[tokio::test]
async fn test_streaming_executes_ordinary_tool_called_with_generate() {
    let ran = Ran::new();
    let planner = with_surface("search", "s1", json!({"query": "hotels"}));
    let mut request = RunRequest::new("make a card");
    request.options.tools.push(search(&ran));
    let kinds = drive_with(&agent(&planner, &designer(&card())), request).await;
    assert_eq!(ran.all(), ["search:hotels"]);
    assert_eq!(
        of(&kinds, "result", "s1"),
        [&json!(["result", "s1", "Ritz near hotels"])]
    );
    operation(&envelope(&kinds), "createSurface");
}

/// The tool belongs to the agent, and the request has none.
#[tokio::test]
async fn test_mixed_batch_executes_agent_default_tool() {
    let ran = Ran::new();
    let planner = with_surface("search", "s1", json!({"query": "hotels"}));
    let kinds = drive(&agent_with(&planner, search(&ran), &designer(&card()))).await;
    assert_eq!(ran.all(), ["search:hotels"]);
    assert_eq!(of(&kinds, "result", "s1").len(), 1);
}

#[tokio::test]
async fn test_mixed_batch_tool_error_result_is_generic_not_leaking() {
    let planner = with_surface("search", "s1", json!({}));
    let search = failing_tool("search", "boom sk-super-secret-token");
    let kinds = drive(&agent_with(&planner, search, &designer(&card()))).await;
    let error = of(&kinds, "result", "s1")[0][2].as_str().unwrap();
    assert!(
        error.contains("Error: Function failed.") && !error.contains("sk-super"),
        "{error}"
    );
    operation(&envelope(&kinds), "createSurface");
}

fn browser() -> Tool {
    Tool::declaration("browser_action", "d", json!({"type": "object"}))
}

#[tokio::test]
async fn test_mixed_batch_client_tool_left_as_user_input_not_synthesized() {
    let planner = with_surface("browser_action", "c1", json!({}));
    let kinds = drive(&agent_with(&planner, browser(), &designer(&card()))).await;
    assert_eq!(of(&kinds, "result", "c1"), [&json!(null); 0]);
    operation(&envelope(&kinds), "createSurface");
    assert_eq!(planner.calls(), 1);
}

/// The same for a screen: the client gets the call of its own tool without a result, and runs it.
#[tokio::test]
async fn test_bridge_client_tool_with_generate_surfaces_resumable_not_synthesized() {
    let planner = with_surface("browser_action", "c1", json!({}));
    let input = json!({
        "messages": [{"role": "user", "content": "hi"}],
        "tools": [{"name": "browser_action", "description": "d", "parameters": {"type": "object"}}],
    });
    let events = play(&AgUiAgent::new(agent(&planner, &designer(&card()))), &input).await;
    let ids = |kind: &str| -> Vec<String> {
        let events = of_type(&events, kind);
        items(&events)
            .map(|event| event["toolCallId"].as_str().unwrap().to_owned())
            .collect()
    };
    let started = of_type(&events, "TOOL_CALL_START");
    let started: Vec<_> = items(&started)
        .map(|event| {
            (
                event["toolCallName"].as_str().unwrap(),
                event["toolCallId"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(started.contains(&("browser_action", "c1")));
    assert!(!ids("TOOL_CALL_RESULT").contains(&"c1".to_owned()));
    for call in [("generate_a2ui", "g1"), ("render_a2ui", "r1")] {
        assert!(started.contains(&call), "{call:?} is not in {events}");
    }
    assert!(ids("TOOL_CALL_RESULT").contains(&"g1".to_owned()));
    assert!(ids("TOOL_CALL_ARGS").contains(&"r1".to_owned()));
    // The model waits for the client. The messages are not sent again: they would change the order on the screen.
    assert_eq!(planner.calls(), 1);
    assert_eq!(items(&of_type(&events, "RUN_FINISHED")).count(), 1);
    assert_eq!(items(&of_type(&events, "MESSAGES_SNAPSHOT")).count(), 0);
}

#[tokio::test]
async fn test_mixed_batch_surfaces_approval_request_and_stops() {
    let wire = tool("wire_money", &[], |_| panic!("nobody agreed")).needs_approval();
    let planner = with_surface("wire_money", "w1", json!({}));
    let kinds = drive(&agent_with(&planner, wire, &designer(&card()))).await;
    assert_eq!(of(&kinds, "result", "w1"), [&json!(null); 0]);
    assert_eq!(of(&kinds, "approval", "wire_money").len(), 1);
    assert_eq!(planner.calls(), 1);
}

/// Each answer of the model stays a message of its own, with the results behind it.
#[tokio::test]
async fn test_core_a2ui_preserves_inner_turn_boundaries_for_continuation() {
    let ran = Ran::new();
    let thinks = |text: &str, id: &str| json!({"type": "text_reasoning", "text": text, "id": id});
    let planner = FakeClient::new([
        reply(&[json!([
            thinks("Find source data first.", "reasoning-1"),
            call("search", "search-1", json!({"query": "first"})),
        ])]),
        reply(&[json!([
            thinks("Use the first result for the surface.", "reasoning-2"),
            call("search", "search-2", json!({"query": "second"})),
            call("generate_a2ui", "generate-1", json!({"intent": "create"})),
        ])]),
        says("Done."),
    ]);
    let mut stream = agent_with(&planner, search(&ran), &designer(&card()))
        .respond(RunRequest::new("make a card"));
    let mut results = Vec::new();
    in_time(async {
        while let Some(update) = stream.next().await {
            let contents = as_json(update.unwrap().contents);
            let found = items(&contents).filter(|it| it["type"] == "function_result");
            results.extend(found.map(|it| it["call_id"].as_str().unwrap().to_owned()));
        }
    })
    .await;
    assert_eq!(ran.all(), ["search:first", "search:second"]);
    assert_eq!(results, ["search-1", "r1", "search-2", "generate-1"]);
    let seen = messages_of(&planner.requests()[2]);
    let seen: Value = items(&seen)
        .map(|message| {
            let contents = items(&message["contents"]);
            let contents: Value = contents
                .map(|it| json!([it["type"], it["call_id"]]))
                .collect();
            json!([message["role"], contents])
        })
        .collect();
    let expected = json!([
        ["user", [["text", null]]],
        [
            "assistant",
            [["text_reasoning", null], ["function_call", "search-1"]]
        ],
        ["tool", [["function_result", "search-1"]]],
        [
            "assistant",
            [
                ["text_reasoning", null],
                ["function_call", "search-2"],
                ["function_call", "generate-1"]
            ]
        ],
        [
            "tool",
            [
                ["function_result", "search-2"],
                ["function_result", "generate-1"]
            ]
        ],
    ]);
    assert_eq!(seen, expected);
}
