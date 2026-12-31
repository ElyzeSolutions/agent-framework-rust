//! Which runs of a server have surfaces.

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions};
use agent_framework_testkit::tool;

use super::*;
use crate::support::{Stub, play};

/// The tools that the agent of the server gets.
async fn tools_with(options: AgUiOptions, forwarded: Value, tools: &[&str]) -> Vec<String> {
    let stub = Stub::new(&json!([]));
    let declare =
        |name: &&str| json!({"name": name, "description": "", "parameters": {"type": "object"}});
    let tools: Vec<Value> = tools.iter().map(declare).collect();
    let input = json!({
        "messages": [{"role": "user", "content": "make a card"}],
        "tools": tools,
        "forwardedProps": forwarded,
    });
    play(&AgUiAgent::with_options(stub.clone(), options), &input).await;
    stub.tools()
}

fn on() -> AgUiOptions {
    AgUiOptions::new().a2ui(a2ui(&designer(&card())))
}

#[tokio::test]
async fn test_inject_flag_sourced_from_forwarded_props_only() {
    let has_tool = async |forwarded: Value| !tools_with(on(), forwarded, &[]).await.is_empty();
    assert!(has_tool(json!({"injectA2UITool": true})).await);
    assert!(!has_tool(json!({"injectA2UITool": false})).await);
    assert!(!has_tool(json!({"inject_a2ui_tool": false})).await);
    // Without a word of the client, the server decides.
    assert!(has_tool(json!({})).await);
    assert!(has_tool(Value::Null).await);
    assert!(has_tool(json!({"context": [{"description": "x", "value": "y"}]})).await);
}

#[tokio::test]
async fn test_plan_injection_off_without_flag() {
    for forwarded in [
        Value::Null,
        json!({}),
        json!({"injectA2UITool": true}),
        json!({"injectA2UITool": false}),
    ] {
        assert_eq!(
            tools_with(AgUiOptions::new(), forwarded, &[]).await,
            [""; 0]
        );
    }
}

#[tokio::test]
async fn test_plan_injection_wraps_and_drops_render_tool() {
    let wish = json!({"injectA2UITool": true});
    let tools = tools_with(on(), wish, &["some_other_tool", "render_a2ui"]).await;
    assert_eq!(tools, ["some_other_tool", "generate_a2ui"]);
}

#[tokio::test]
async fn test_plan_injection_string_flag_names_render_tool_to_drop() {
    let wish = json!({"injectA2UITool": "render_custom"});
    let tools = tools_with(on(), wish, &["render_custom", "render_a2ui"]).await;
    assert_eq!(tools, ["render_a2ui", "generate_a2ui"]);
}

#[tokio::test]
async fn test_plan_injection_user_prevails_when_generate_already_wired() {
    let wish = json!({"injectA2UITool": true});
    let tools = tools_with(on(), wish, &["generate_a2ui", "render_a2ui"]).await;
    assert_eq!(tools, ["generate_a2ui", "render_a2ui"]);
}

#[tokio::test]
async fn test_plan_injection_skips_already_wrapped_agent() {
    let stub = Stub::new(&json!([]));
    let wrapped = A2uiAgent::new(Arc::new(stub.clone()), a2ui(&designer(&card())));
    let input = json!({
        "messages": [{"role": "user", "content": "make a card"}],
        "forwardedProps": {"injectA2UITool": true},
    });
    play(&AgUiAgent::with_options(wrapped, on()), &input).await;
    assert_eq!(stub.tools(), ["generate_a2ui"]);
}

#[tokio::test]
async fn test_plan_injection_runtime_false_beats_backend_opt_in() {
    assert_eq!(
        tools_with(on(), json!({"injectA2UITool": false}), &[]).await,
        [""; 0]
    );
    assert_eq!(tools_with(on(), json!({}), &[]).await, ["generate_a2ui"]);
}

#[tokio::test]
async fn test_run_agent_stream_auto_wraps_and_drops_render_tool() {
    let stub = Stub::new(
        &json!([{"contents": [{"type": "text", "text": "hi there"}], "role": "assistant"}]),
    );
    let input = json!({
        "messages": [{"role": "user", "content": "make a card"}],
        "tools": [{"name": "render_a2ui", "description": "render", "parameters": {"type": "object", "properties": {}}}],
        "context": [{"description": A2UI_SCHEMA_CONTEXT, "value": r#"{"components":{}}"#}],
        "forwardedProps": {"injectA2UITool": true},
    });
    play(&AgUiAgent::with_options(stub.clone(), on()), &input).await;
    assert_eq!(stub.tools(), ["generate_a2ui"]);
    // The components of the client came with the request.
    let text = stub.messages()[0]["contents"][0]["text"].clone();
    assert!(text.as_str().unwrap().contains(r#"{"components":{}}"#));
}

/// A tool of the program with this name wins. Two tools with one name would be an error.
#[tokio::test]
async fn test_a2ui_existing_tool_names_includes_agent_default_tools() {
    let planner = FakeClient::new([says("Done.")]);
    let own = tool("generate_a2ui", &[], |_| "mine".to_owned());
    let agent = AgUiAgent::with_options(chat_agent(&planner, own), on());
    play(&agent, &crate::support::user("make a card")).await;
    assert_eq!(tools_in(&planner, 0), ["generate_a2ui"]);
    let description = planner.requests()[0].options.tools[0]
        .spec()
        .description
        .clone();
    assert_eq!(description, "");
}
