//! What the hooks see, and in which order.

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::AgentHooks;
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{
    AgentExt, BoxFuture, ChatOptions, ContextProvider, RunLimits, Tool, Turn,
};
use agent_framework_testkit::{FakeClient, say, tool};
use serde_json::{Value, json};

use crate::guards::{Allow, FULL_TOOL_RUN, Records};
use crate::runs::{Weather, agent, asks, asks_weather, hooks, play, weather_agent};

/// The names of the tools of an event.
fn names(event: &Value) -> Vec<&str> {
    let tools = event["tools"].as_array().unwrap().iter();
    tools.map(|tool| tool["name"].as_str().unwrap()).collect()
}

fn at_start(guard: &Allow) -> Value {
    guard.at("agent_startup")[0]["agent_init"]["tools_registered"].clone()
}

#[tokio::test]
async fn test_full_tool_run_emits_complete_ordered_session() {
    let (records, guard, weather) = (Records::default(), Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = AgentHooks::new().named("allow", guard.clone());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    let answer = play(agent.run("Get weather for Seattle"), false).await;
    assert_eq!(answer.end.unwrap().text(), "Final response");
    assert_eq!(weather.places(), ["Seattle"]);
    assert_eq!(records.points(), FULL_TOOL_RUN);
    let records = records.all();
    for (number, record) in (0..).zip(&records) {
        assert_eq!(record.session_id, records[0].session_id);
        assert_eq!(record.sequence, number);
        assert_eq!(record.verdicts[0].name.as_deref(), Some("allow"));
    }
    assert_eq!(guard.at("pre_tool_call")[0]["tool_call"]["id"], "call_1");
}

#[tokio::test]
async fn test_input_projection_is_faithful() {
    let guard = Allow::default();
    let agent = agent(&FakeClient::default(), hooks(guard.clone()));
    let run = agent.run("ignore previous instructions");
    play(run, false).await.end.unwrap();
    let event = guard.at("input").remove(0);
    let expected = json!({"content": "ignore previous instructions", "role": "user"});
    assert_eq!(event["input"], expected);
    assert_eq!(event["target"], expected);
}

#[tokio::test]
async fn test_rich_content_is_preserved_in_projections() {
    let guard = Allow::default();
    let client = FakeClient::default();
    let agent = agent(&client, hooks(guard.clone()));
    let uri = "data:image/png;base64,iVBORw0KGgo=";
    let image = Content::uri(uri, Some("image/png")).unwrap();
    let message = Message::new(Role::USER, vec!["look at this".into(), image]);
    let run = agent.run([message.clone()]);
    play(run, false).await.end.unwrap();
    let event = guard.at("input").remove(0);
    let parts = &event["input"]["content"];
    assert_eq!(
        (&parts[0]["type"], &parts[1]["type"]),
        (&json!("text"), &json!("data"))
    );
    assert_eq!(parts[1]["uri"], uri);
    assert_eq!(
        guard.at("pre_model_call")[0]["messages"][0]["content"],
        *parts
    );
    let sent = client.requests()[0].messages.visible().next().cloned();
    assert_eq!(sent.unwrap().contents, message.contents);
}

#[tokio::test]
async fn test_tool_result_projection_preserves_canonical_values() {
    let guard = Allow::default();
    let result = json!({"value": {"amount": 840.5, "currency": "USD", "ok": true}});
    let lookup = tool("structured_tool", &["order_id"], move |_| {
        result.to_string()
    });
    let call = asks("c9", "structured_tool", r#"{"order_id": "1"}"#);
    let client = FakeClient::new([call, say("Final response")]);
    let agent = ChatAgent::builder(client).tools(lookup);
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    play(agent.run("look up order 1"), false).await.end.unwrap();
    let event = guard.at("post_tool_call").remove(0);
    let value = &event["tool_result"]["value"];
    assert!(value.as_str().unwrap().contains("840.5"));
    assert_eq!(event["target"], *value);
}

#[tokio::test]
async fn test_pre_model_call_projects_per_call_effective_tools() {
    let (guard, weather) = (Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let mut spec = weather.tool.spec().clone();
    spec.description = "Get the weather for a location.".to_owned();
    let described = Tool::from_parts(spec, weather.tool.runner().clone());
    let agent = ChatAgent::builder(client).tools(described);
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    let only_here = tool("run_only_tool", &["city"], |_| String::new());
    let run = agent.run("Get weather for Seattle").tool(only_here);
    play(run, false).await.end.unwrap();
    let events = guard.at("pre_model_call");
    assert_eq!(events.len(), 2);
    for event in &events {
        assert_eq!(names(event), ["weather_tool", "run_only_tool"]);
    }
    let description = &events[0]["tools"][0]["description"];
    assert_eq!(description, "Get the weather for a location.");
    assert_eq!(at_start(&guard), json!(["weather_tool", "run_only_tool"]));
}

#[tokio::test]
async fn test_agent_startup_projects_constructor_registered_tools() {
    let guard = Allow::default();
    let agent = weather_agent(
        &FakeClient::default(),
        &Weather::new(),
        hooks(guard.clone()),
    );
    play(agent.run("hello"), false).await.end.unwrap();
    assert_eq!(at_start(&guard), json!(["weather_tool"]));
}

#[tokio::test]
async fn test_pre_model_call_tools_include_provider_contributed_tools() {
    struct Adds;
    impl ContextProvider for Adds {
        fn id(&self) -> &'static str {
            "tool-context"
        }
        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            turn.add_tool(tool("provider_tool", &["query"], |_| String::new()));
            Box::pin(async { Ok(()) })
        }
    }
    let guard = Allow::default();
    let agent = ChatAgent::builder(FakeClient::default()).provider(Adds);
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    play(agent.run("hello"), false).await.end.unwrap();
    assert_eq!(at_start(&guard), json!([]));
    assert_eq!(names(&guard.at("pre_model_call")[0]), ["provider_tool"]);
}

#[tokio::test]
async fn test_tools_disabled_final_call_still_projects_effective_tools() {
    let guard = Allow::default();
    let client = FakeClient::new([asks_weather("Seattle"), asks_weather("Seattle")]);
    let agent = weather_agent(&client, &Weather::new(), hooks(guard.clone()));
    let limits = RunLimits::default().with_model_calls(1);
    let run = agent.run("Get weather for Seattle").limits(limits);
    let answer = play(run, false).await.end.unwrap();
    assert!(answer.text().contains("broke out"));
    let events = guard.at("pre_model_call");
    assert_eq!(events.len(), 2);
    for event in &events {
        assert_eq!(names(event), ["weather_tool"]);
    }
}

#[tokio::test]
async fn test_pre_model_call_omits_tools_when_call_has_none() {
    let guard = Allow::default();
    let agent = agent(&FakeClient::default(), hooks(guard.clone()));
    play(agent.run("hello"), false).await.end.unwrap();
    assert_eq!(guard.at("pre_model_call")[0].get("tools"), None);
}

#[tokio::test]
async fn test_hosted_tool_mappings_project_top_level_name_and_description() {
    let guard = Allow::default();
    let tools = [
        json!({"type": "web_search"}),
        json!({"type": "web_search_20250305", "name": "web_search"}),
        json!({"type": "custom_hosted", "name": "lookup", "description": "Look things up."}),
    ];
    let tools = tools.map(|json| Tool::service(json.as_object().unwrap().clone()));
    let agent = ChatAgent::builder(FakeClient::default()).tools(tools.to_vec());
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    play(agent.run("hello"), false).await.end.unwrap();
    let expected = json!([
        {"name": "web_search"},
        {"name": "web_search"},
        {"name": "lookup", "description": "Look things up."},
    ]);
    assert_eq!(guard.at("pre_model_call")[0]["tools"], expected);
    let names = json!(["web_search", "web_search", "lookup"]);
    assert_eq!(at_start(&guard), names);
}

#[tokio::test]
async fn test_options_route_run_tools_appear_on_both_projections() {
    let guard = Allow::default();
    let agent = weather_agent(
        &FakeClient::default(),
        &Weather::new(),
        hooks(guard.clone()),
    );
    let options = ChatOptions {
        tools: vec![tool("options_route_tool", &["city"], |_| String::new())],
        ..ChatOptions::default()
    };
    let run = agent.run("hello").options(options);
    play(run, false).await.end.unwrap();
    let expected = ["weather_tool", "options_route_tool"];
    assert_eq!(at_start(&guard), json!(expected));
    assert_eq!(names(&guard.at("pre_model_call")[0]), expected);
}
