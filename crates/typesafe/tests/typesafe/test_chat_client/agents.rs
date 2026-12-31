//! The client in an agent.

use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, JsonMap, Result};
use agent_framework_core::{
    AgentExt as _, BoxFuture, ChatOptions, Session, Tool, ToolSource, Values,
};
use agent_framework_testkit::FakeTransport;
use agent_framework_typesafe::{Question, Questions, SystemOneResponse, TypeSafeChatClient};
use serde_json::{Value, json};

use crate::service::{asking, choice, client_of, noul, questions, reply, run, usual_reply};

type Seen = Arc<Mutex<Vec<Value>>>;

/// A tool that notes its arguments.
fn tool(
    name: &str,
    schema: Value,
    answer: impl Fn(&JsonMap, usize) -> String + Send + Sync + 'static,
) -> (Tool, Seen) {
    let seen = Seen::default();
    let calls = Arc::clone(&seen);
    let run = move |arguments: JsonMap, _| {
        let mut calls = calls.lock().unwrap();
        calls.push(Value::from(arguments.clone()));
        let answer = answer(&arguments, calls.len());
        async move { answer }
    };
    let description = format!("The tool {name}.");
    (Tool::with_schema(name, description, schema, run), seen)
}

fn calls(seen: &Seen) -> Vec<Value> {
    seen.lock().unwrap().clone()
}

fn answers(answer: &AgentResponse) -> &SystemOneResponse {
    answer.raw.get().expect("the answers")
}

fn agent(client: TypeSafeChatClient, tool: Tool) -> ChatAgent {
    let agent = ChatAgent::builder(client).tools(tool).options(&asking());
    agent.build().unwrap()
}

#[test]
fn test_agent_integration_preserves_structured_value() {
    let server = FakeTransport::new().reply(usual_reply());
    let agent = ChatAgent::builder(client_of(&server))
        .name("Evaluator")
        .instructions("Evaluate the request.");
    let agent = agent.build().unwrap();
    let run_ = agent.run("Please help now.").options(asking());
    let answer = run(async { run_.await.unwrap() });
    assert_eq!(answers(&answer).noul("urgent"), Some(0.9));
    let state = &server.bodies()[0]["state"];
    assert_eq!(state["instructions"], "Evaluate the request.");
}

#[test]
fn test_local_tool_executes_once_then_returns_structured_response() {
    let city = json!({"enum": ["Seattle", "Paris"], "type": "string"});
    let schema = json!({
        "type": "object",
        "properties": {"city": city, "detailed": {"type": "boolean"}},
        "required": ["city", "detailed"],
    });
    let (weather, seen) = tool("weather", schema, |arguments, _| {
        let city = arguments["city"].as_str().unwrap();
        format!("Weather for {city}; detailed={}", arguments["detailed"])
    });
    let server = FakeTransport::new()
        .reply(reply(json!({
            "urgent": noul(0.1),
            "__af_tool__.route": choice("t0"),
            "__af_tool__.t0.a0.value": choice("v0"),
            "__af_tool__.t0.a1.value": noul(0.9),
        })))
        .reply(reply(json!({"urgent": noul(0.8)})));
    let agent = agent(client_of(&server), weather);
    let answer = run(async {
        agent
            .run("Give me detailed Seattle weather.")
            .await
            .unwrap()
    });
    assert_eq!(calls(&seen), [json!({"city": "Seattle", "detailed": true})]);
    assert!(answers(&answer).answers.keys().eq(["urgent"]));
    let text = "Weather for Seattle; detailed=true";
    assert!(answer.text().ends_with(text));
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0]["questions"].get("__af_tool__.route").is_some());
    assert_eq!(bodies[1]["questions"], Value::from(questions().to_json()));
    let messages = bodies[1]["state"]["messages"].as_array().unwrap();
    let contents = messages
        .iter()
        .flat_map(|message| message["contents"].as_array().unwrap());
    let results: Vec<_> = contents
        .filter(|content| content["type"] == "function_result")
        .collect();
    let [result] = results.as_slice() else {
        panic!("one result")
    };
    assert_eq!(result["result"], text);
    assert_eq!(result["items"], json!([{"type": "text", "text": text}]));
}

/// The tools of a server that is connected already.
struct Connected(Tool);

impl ToolSource for Connected {
    fn tools<'a>(
        &'a self,
        _: &'a Values,
        _: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(async { Ok(vec![self.0.clone()]) })
    }
}

#[test]
fn test_agent_expands_and_executes_compatible_mcp_tool() {
    let (refresh, seen) = tool("refresh_cache", json!({}), |_, _| "refreshed".to_owned());
    let server = FakeTransport::new()
        .reply(reply(json!({
            "urgent": noul(0.1), "__af_tool__.route": choice("t0"),
        })))
        .reply(reply(json!({"urgent": noul(0.6)})));
    let agent = ChatAgent::builder(client_of(&server)).tool_source(Connected(refresh));
    let agent = agent.options(&asking()).build().unwrap();
    let answer = run(async { agent.run("Refresh the cache.").await.unwrap() });
    assert_eq!(calls(&seen).len(), 1);
    assert_eq!(answers(&answer).noul("urgent"), Some(0.6));
    assert!(answer.text().ends_with("refreshed"));
}

#[test]
fn test_tool_approval_pauses_before_execution() {
    let (guarded, seen) = tool("guarded", json!({}), |_, _| "done".to_owned());
    let server = FakeTransport::new().reply(reply(json!({
        "urgent": noul(0.1), "__af_tool__.route": choice("t0"),
    })));
    let agent = agent(client_of(&server), guarded.needs_approval());
    let answer = run(async { agent.run("Run the guarded action.").await.unwrap() });
    assert_eq!(calls(&seen).len(), 0);
    let mut contents = answer.messages.iter().flat_map(|message| &message.contents);
    assert!(contents.any(|content| content.type_name() == "function_approval_request"));
}

#[test]
fn test_session_can_route_a_tool_on_later_independent_runs() {
    let (increment, seen) = tool("increment", json!({}), |_, count| count.to_string());
    let route = || reply(json!({"urgent": noul(0.1), "__af_tool__.route": choice("t0")}));
    let server = FakeTransport::new()
        .reply(route())
        .reply(reply(json!({"urgent": noul(0.6)})))
        .reply(route())
        .reply(reply(json!({"urgent": noul(0.7)})));
    let agent = agent(client_of(&server), increment);
    let session = Session::new();
    let (first, second) = run(async {
        let first = agent.run("Increment once.").session(&session).await;
        let second = agent.run("Increment again.").session(&session).await;
        (first.unwrap(), second.unwrap())
    });
    assert_eq!(calls(&seen).len(), 2);
    assert_eq!(answers(&first).noul("urgent"), Some(0.6));
    assert_eq!(answers(&second).noul("urgent"), Some(0.7));
    assert_eq!(server.sent().len(), 4);
}

#[test]
fn test_multiple_tool_roundtrips_return_consolidated_results() {
    let city = json!({"enum": ["Seattle", "Amsterdam"], "type": "string"});
    let schema = json!({"type": "object", "properties": {"city": city}, "required": ["city"]});
    let (weather, seen) = tool("weather", schema, |arguments, _| {
        let text = match arguments["city"].as_str() {
            Some("Seattle") => "Seattle is rainy and 18 C.",
            _ => "Amsterdam is sunny and 24 C.",
        };
        text.to_owned()
    });
    let call = |city: &str, label: &str| {
        reply(json!({
            "better_city": choice(city),
            "__af_tool__.route": choice("t0"),
            "__af_tool__.t0.a0.value": choice(label),
        }))
    };
    let server = FakeTransport::new()
        .reply(call("Seattle", "v0"))
        .reply(call("Amsterdam", "v1"))
        .reply(reply(json!({
            "better_city": choice("Amsterdam"), "__af_tool__.route": choice("none"),
        })));
    let client = TypeSafeChatClient::builder().transport(server.clone());
    let client = client.tool_calls(NonZeroUsize::new(4).unwrap());
    let better = Question::choice([("Seattle", Value::Null), ("Amsterdam", Value::Null)]);
    let better =
        better.with_instructions("Which city has better weather based on the tool results?");
    let options = ChatOptions {
        response_format: Some(Questions::new().with("better_city", better).into()),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(client.build().unwrap()).tools(weather);
    let agent = agent.options(&options).build().unwrap();
    let question = "Compare Seattle and Amsterdam weather.";
    let answer = run(async { agent.run(question).await.unwrap() });
    let expected = [json!({"city": "Seattle"}), json!({"city": "Amsterdam"})];
    assert_eq!(calls(&seen), expected);
    let last = answer.messages.last().unwrap();
    assert_eq!(
        last.text(),
        "Seattle is rainy and 18 C.\nAmsterdam is sunny and 24 C.\nbetter_city: Amsterdam"
    );
}
