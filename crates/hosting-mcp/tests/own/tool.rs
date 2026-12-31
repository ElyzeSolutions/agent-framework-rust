//! One tool.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Content, ErrorKind, Result};
use agent_framework_hosting::{AgentState, RecentSessions};
use agent_framework_hosting_mcp::{AgentMcpTool, AgentMcpToolBuilder};
use agent_framework_testkit::{Act, ActingAgent, agent_update, in_time};
use serde_json::{Value, json};

use crate::common::{ana, arguments, call, named, recording, texts};

fn builder(agent: &str) -> AgentMcpToolBuilder {
    AgentMcpTool::builder(AgentState::new(named(&recording(), agent).build().unwrap()))
}

fn conversation(agent: &ActingAgent) -> AgentMcpTool {
    let agent = agent
        .clone()
        .with_info(|info| info.name = Some("agent".into()));
    AgentMcpTool::builder(AgentState::new(agent))
        .parameter("chat", json!({"type": "string"}))
        .session_parameter("chat")
        .build()
        .unwrap()
}

#[test]
fn a_mistake_in_the_definition_is_found_at_the_start() {
    let text = || json!({"type": "string"});
    let wrong = [
        builder("a").parameter("task", text()),
        builder("a").option_parameter("task", text()),
        builder("a")
            .parameter("model", text())
            .option_parameter("model", text()),
        builder("a")
            .parameter("twice", text())
            .parameter("twice", text()),
        builder("a").required(["unknown"]),
        // An option of the run is no place for the id of a conversation.
        builder("a")
            .option_parameter("user", text())
            .session_parameter("user"),
        // Nobody could read this schema without a request to another server.
        builder("a").parameter("other", json!({"$ref": "https://example.com/schema.json"})),
        AgentMcpTool::builder(AgentState::new(
            ActingAgent::saying("ok").with_info(|info| info.name = None),
        )),
    ];
    for (index, tool) in wrong.into_iter().enumerate() {
        let error = tool.build().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{index}: {error}");
    }
}

#[test]
fn a_name_has_only_the_signs_of_the_protocol() {
    let names = [
        ("Research Agent", "Research_Agent"),
        ("a.b-c_d", "a.b-c_d"),
        ("  Käse & Wein! ", "K_se_Wein"),
        ("日本", "agent"),
        ("a\0\0b", "a_b"),
        ("__x__", "x"),
    ];
    for (agent, name) in names {
        assert_eq!(builder(agent).build().unwrap().name(), name, "{agent}");
    }
}

#[tokio::test]
async fn an_option_with_a_wrong_form_is_a_mistake_of_the_caller() {
    // The schema of the program allows more than the option can hold.
    let tool = builder("agent").option_parameter("max_tokens", json!({}));
    let tool = tool.build().unwrap();

    for value in [json!("secret-value"), json!(-1), json!(0.5), json!(1e300)] {
        let given = json!({"task": "hello", "max_tokens": value});
        let error = call(&tool, "agent", &given).await.unwrap_err();
        let expected = "MCP tool argument 'max_tokens' must be a positive whole number.";
        assert_eq!(error.message, expected);
    }
}

#[tokio::test]
async fn the_place_of_a_mistake_is_a_path() {
    let list = json!({"type": "array", "items": {"type": "object", "required": ["name"]}});
    let tool = builder("agent").parameter("people", list).build().unwrap();

    let given = json!({"task": "hello", "people": [{"name": "Ana"}, {}]});
    let error = call(&tool, "agent", &given).await.unwrap_err();

    let expected = "Invalid MCP tool arguments at $.people[1] (failed 'required').";
    assert_eq!(error.message, expected);
}

#[tokio::test]
async fn calls_without_a_conversation_know_nothing_of_each_other() {
    let client = recording();
    let state = AgentState::new(named(&client, "agent").build().unwrap());
    let tool = AgentMcpTool::builder(state).build().unwrap();

    for task in ["first", "second"] {
        call(&tool, "agent", &json!({"task": task})).await.unwrap();
    }

    assert_eq!(texts(&client), [["first"], ["second"]]);
}

#[tokio::test]
async fn a_dropped_call_stops_the_run_and_saves_the_session() {
    let agent = ActingAgent::new(Act::Endless(Box::new(agent_update(
        Some("m"),
        vec![Content::text("a")],
    ))));
    let tool = conversation(&agent);
    let stop = StopToken::new();
    let given = arguments(&json!({"task": "hello", "chat": "c"}));

    let owner = ana();
    let run = tool.call_tool(&owner, "agent", given, &stop);
    let left = tokio::time::timeout(Duration::from_millis(50), run).await;

    assert!(left.is_err(), "the run has no end");
    in_time(agent.until_open(0)).await;
    let key = tool.state().key(&owner, "c").unwrap();
    in_time(async {
        while tool.state().busy_sessions() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    let saved = tool.state().session_store().load(&key).await.unwrap();
    assert!(saved.is_some());
    // The token of the caller is still good for another call.
    assert!(!stop.is_stopped());
}

#[tokio::test]
async fn a_stopped_call_ends_with_the_fixed_text() {
    let agent = ActingAgent::new(Act::Endless(Box::new(agent_update(
        Some("m"),
        vec![Content::text("a")],
    ))));
    let tool = conversation(&agent);
    let stop = StopToken::new();
    let owner = ana();
    let given = arguments(&json!({"task": "hello", "chat": "c"}));

    let run = tool.call_tool(&owner, "agent", given, &stop);
    let stopper = async {
        agent.until_open(1).await;
        stop.stop("enough");
    };
    let (end, ()) = in_time(async { tokio::join!(run, stopper) }).await;

    let result = serde_json::to_value(end.unwrap()).unwrap();
    assert_eq!(result["isError"], true);
    assert_eq!(result["content"][0]["text"], "Error executing tool agent");
    in_time(agent.until_open(0)).await;
}

#[tokio::test]
async fn a_finished_call_leaves_the_token_of_the_caller_alone() {
    let tool = conversation(&ActingAgent::saying("ok"));
    let stop = StopToken::new();
    for _ in 0..2 {
        let given = arguments(&json!({"task": "hello", "chat": "c"}));
        let end = in_time(tool.call_tool(&ana(), "agent", given, &stop)).await;
        assert_eq!(end.unwrap().is_error, Some(false));
    }
    assert!(!stop.is_stopped());
}

#[tokio::test]
async fn a_panic_of_the_agent_is_a_failed_call() {
    let tool = conversation(&ActingAgent::new(Act::Panic));
    let given = json!({"task": "hello", "chat": "c"});
    let result = call(&tool, "agent", &given).await.unwrap();
    let result = serde_json::to_value(result).unwrap();
    assert_eq!(result["isError"], true);
    assert_eq!(
        result["content"][0]["text"],
        Value::from("Error executing tool agent")
    );
}

/// The function of the program can wait for another server, and the caller does not want to wait with it.
#[tokio::test]
async fn a_call_stops_while_the_agent_is_made() {
    let state = AgentState::from_factory_each_time("agent", || {
        std::future::pending::<Result<ActingAgent>>()
    });
    let tool = AgentMcpTool::builder(state).build().unwrap();
    let stop = StopToken::new();
    let owner = ana();
    let given = arguments(&json!({"task": "hello"}));

    let run = tool.call_tool(&owner, "agent", given, &stop);
    let stopper = async { stop.stop("enough") };
    let (end, ()) = in_time(async { tokio::join!(run, stopper) }).await;

    let result = serde_json::to_value(end.unwrap()).unwrap();
    assert_eq!(result["content"][0]["text"], "Error executing tool agent");
}

#[tokio::test]
async fn a_conversation_that_is_too_long_says_so() {
    let sessions = RecentSessions::default().session_bytes(10);
    let state = AgentState::new(ActingAgent::saying("ok")).sessions(Arc::new(sessions));
    let tool = AgentMcpTool::builder(state)
        .name("guide")
        .parameter("chat", json!({"type": "string"}))
        .session_parameter("chat")
        .build()
        .unwrap();
    let given = json!({"task": "hello", "chat": "c"});

    let first = call(&tool, "guide", &given).await.unwrap();
    assert_eq!(first.is_error, Some(false));
    let second = call(&tool, "guide", &given).await.unwrap();

    let second = serde_json::to_value(second).unwrap();
    assert_eq!(second["isError"], true);
    let reason = "This conversation is too long for the server. Start a new one.";
    let expected = format!("Error executing tool guide: {reason}");
    assert_eq!(second["content"][0]["text"], expected);
}
