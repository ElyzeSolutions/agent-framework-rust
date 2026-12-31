//! A person approved exact arguments. A changed call is another call, and needs another decision.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Debug;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, JsonMap, Message};
use agent_framework_core::{Middleware, MiddlewareSet, Session, Tool, ToolCall, from_fn};
use agent_framework_testkit::{
    AgentPlayed, FakeAgent, FakeClient, Play, answer, options, restored, results, say,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{DONE, asked, call_of, guarded, id_of, is_idle, local_call, record, seen, user, yes};

/// The arguments of a tool with one value.
#[derive(Deserialize, JsonSchema)]
struct One<T> {
    value: T,
}

/// A tool that keeps its typed values. A person must approve it.
fn typed<T>() -> (Tool, Arc<Mutex<Vec<T>>>)
where
    T: DeserializeOwned + JsonSchema + Send + 'static,
{
    let seen = Arc::new(Mutex::new(Vec::new()));
    let values = Arc::clone(&seen);
    let run = move |arguments: One<T>| {
        values.lock().unwrap().push(arguments.value);
        std::future::ready("ok")
    };
    (Tool::new("capture", "", run).needs_approval(), seen)
}

/// Middleware that only looks at the call.
fn looks(check: impl Fn(&JsonMap) + Send + Sync + 'static) -> impl Middleware<ToolCall> {
    from_fn(move |call: &mut ToolCall, next| {
        check(&call.arguments);
        Box::pin(async move { next.run(call).await })
    })
}

/// Middleware that changes the arguments before the tool.
fn changes(change: impl Fn(&mut JsonMap) + Send + Sync + 'static) -> impl Middleware<ToolCall> {
    from_fn(move |call: &mut ToolCall, next| {
        change(&mut call.arguments);
        Box::pin(async move { next.run(call).await })
    })
}

/// A run with a yes for a call of this tool with these arguments.
async fn run_approved(
    tool: &Tool,
    arguments: Value,
    middleware: impl Middleware<ToolCall> + 'static,
) -> ChatResponse {
    let request = local_call("occurrence", "call", tool.name(), arguments);
    let request = super::request_for(&request);
    let session = Session::new();
    record(&session, std::slice::from_ref(&request));
    let client = FakeClient::new([say(DONE)]);
    let play = Play::new(&client, options(std::slice::from_ref(tool)));
    let play = play
        .session(&session)
        .messages(vec![user(vec![yes(&request)])]);
    let play = play.middleware(MiddlewareSet::new().with_tool(middleware));
    play.whole().await.unwrap().response
}

/// The new request. No result comes with it.
fn new_request(response: &ChatResponse) -> Content {
    assert_eq!(results(&response.messages), []);
    let mut requests = asked(&response.messages);
    assert_eq!(requests.len(), 1);
    requests.remove(0)
}

fn is_replacement(request: &Content) -> bool {
    request.additional_properties["_replacement_approval_request"] == json!(true)
}

fn arguments_of(request: &Content) -> Value {
    json!(call_of(request).arguments_map())
}

async fn approve(agent: &FakeAgent, request: &Content, session: &Session, s: bool) -> AgentPlayed {
    let input = user(vec![yes(request)]);
    agent.play(vec![input], session, s).await
}

fn only_request(played: &AgentPlayed) -> Content {
    let mut requests = played.requests();
    assert_eq!(requests.len(), 1);
    requests.remove(0)
}

/// An agent with this tool. Its model calls the tool one time.
fn agent(
    tool: &Tool,
    arguments: &Value,
    middleware: impl Middleware<ToolCall> + 'static,
) -> FakeAgent {
    let call = Content::function_call("call-1", tool.name(), arguments.to_string());
    let client = FakeClient::new([answer(vec![call]), say(DONE)]);
    let agent = FakeAgent::new(&client, std::slice::from_ref(tool));
    agent.middleware(MiddlewareSet::new().with_tool(middleware))
}

#[tokio::test]
async fn test_approved_coercing_arguments_execute_without_replacement() {
    let (tool, values) = typed::<i64>();
    let look = looks(|arguments| assert_eq!(json!(arguments), json!({"value": 3})));
    let response = run_approved(&tool, json!({"value": "3"}), look).await;
    assert_eq!(results(&response.messages), [("call", "ok")]);
    assert_eq!(*values.lock().unwrap(), [3]);
}

async fn binds<T>(raw: Value, expected: T)
where
    T: DeserializeOwned + JsonSchema + Send + Debug + PartialEq + 'static,
{
    let (tool, values) = typed::<T>();
    let response = run_approved(&tool, json!({"value": raw}), looks(|_| {})).await;
    assert_eq!(results(&response.messages), [("call", "ok")]);
    assert_eq!(*values.lock().unwrap(), [expected]);
}

#[tokio::test]
async fn test_approval_binds_values_converted_by_input_model() {
    let texts = ["a".to_owned(), "b".to_owned()];
    binds(json!(["b", "a"]), HashSet::from(texts)).await;
    binds(json!([2, 1]), BTreeSet::from([1, 2])).await;
    binds(json!([1, 2]), (1, 2)).await;
    binds(json!("10.0.0.1"), IpAddr::from([10, 0, 0, 1])).await;
    binds(json!(1.5), 1.5).await;
    binds(json!("x"), 'x').await;
}

async fn asks_again<T>(raw: Value, changed: Value)
where
    T: DeserializeOwned + JsonSchema + Send + 'static,
{
    let (tool, values) = typed::<T>();
    let new = json!({"value": changed});
    let change = changes(move |arguments| {
        arguments.insert("value".to_owned(), changed.clone());
    });
    let response = run_approved(&tool, json!({"value": raw}), change).await;
    assert!(values.lock().unwrap().is_empty());
    let request = new_request(&response);
    assert!(is_replacement(&request));
    assert_eq!(arguments_of(&request), new);
}

/// The tool would get another value. So the person decides again.
#[tokio::test]
async fn test_approval_detects_changes_to_converted_values() {
    asks_again::<HashSet<String>>(json!(["read"]), json!(["read", "delete"])).await;
    asks_again::<Vec<f64>>(json!([0.5, 0.5]), json!([0.5])).await;
    let (one, other) = ("2026-01-02T03:04:05+01:00", "2026-01-02T04:04:05+02:00");
    asks_again::<String>(json!(one), json!(other)).await;
    asks_again::<String>(json!("1.0"), json!("1.00")).await;
}

#[tokio::test]
async fn test_approval_snapshot_distinguishes_exact_values() {
    for (approved, changed) in [(json!(true), json!(1)), (json!(-0.0), json!(0.0))] {
        let (tool, calls) = guarded("typed_value");
        let new = changed.clone();
        let change = changes(move |arguments| {
            arguments.insert("value".to_owned(), new.clone());
        });
        let response = run_approved(&tool, json!({"value": approved}), change).await;
        assert!(is_idle(&calls));
        let value = &arguments_of(&new_request(&response))["value"];
        assert_eq!(value.to_string(), changed.to_string());
    }
}

#[tokio::test]
async fn test_agent_runs_approved_tool_with_converted_arguments() {
    #[derive(Deserialize, JsonSchema, Debug, PartialEq)]
    struct Schedule {
        server: IpAddr,
        tags: HashSet<String>,
    }
    for is_streamed in [false, true] {
        let (tool, values) = typed::<Schedule>();
        let arguments = json!({"value": {"server": "10.0.0.1", "tags": ["b", "a"]}});
        let agent = agent(&tool, &arguments, looks(|_| {}));
        let session = Session::new();
        let first = agent.play("schedule it", &session, is_streamed).await;
        let request = only_request(&first);
        let last = approve(&agent, &request, &session, is_streamed).await;
        let expected = Schedule {
            server: IpAddr::from([10, 0, 0, 1]),
            tags: HashSet::from(["a".to_owned(), "b".to_owned()]),
        };
        assert_eq!(*values.lock().unwrap(), [expected]);
        assert_eq!(last.response().text(), DONE);
    }
}

#[tokio::test]
async fn test_approved_repair_replacement_round_trips_through_json() {
    let raw = json!({"when": "2026-01-02T03:04:05Z", "tags": ["window"], "seats": 6});
    for is_streamed in [false, true] {
        let (tool, calls) = guarded("book");
        let limit = changes(|arguments| {
            if arguments["seats"].as_i64() > Some(4) {
                arguments.insert("seats".to_owned(), json!(4));
            }
        });
        let agent = agent(&tool, &raw, limit);
        let session = Session::new();
        let first = agent.play("book it", &session, is_streamed).await;
        let first = only_request(&first);
        let second = approve(&agent, &first, &session, is_streamed).await;
        let request = only_request(&second);
        assert!(is_idle(&calls));
        assert!(is_replacement(&request));
        let expected = json!({"when": "2026-01-02T03:04:05Z", "tags": ["window"], "seats": 4});
        assert_eq!(arguments_of(&request), expected);

        let session = restored(&session);
        let input = json!(user(vec![yes(&request)])).to_string();
        let input: Message = serde_json::from_str(&input).unwrap();
        let last = agent.play(vec![input.clone()], &session, is_streamed).await;
        assert_eq!(seen(&calls), [expected]);
        assert_eq!(last.response().text(), DONE);
    }
}

/// Reads the number from the field with the wrong name.
fn repair(arguments: &mut JsonMap) {
    if let Some(text) = arguments.remove("count_text") {
        let count: i64 = text.as_str().unwrap().parse().unwrap();
        arguments.insert("count".to_owned(), json!(count));
    }
}

#[tokio::test]
async fn test_approved_argument_repair_requires_replacement_approval() {
    for is_streamed in [false, true] {
        let (tool, calls) = guarded("approved_count");
        let agent = agent(&tool, &json!({"count_text": "3"}), changes(repair));
        let session = Session::new();
        let first = agent.play("count", &session, is_streamed).await;
        let first = only_request(&first);
        let second = approve(&agent, &first, &session, is_streamed).await;
        let request = only_request(&second);
        assert!(is_idle(&calls));
        assert_ne!(id_of(&request), id_of(&first));
        assert!(is_replacement(&request));
        assert_eq!(call_of(&request).id, call_of(&first).id);
        assert_eq!(arguments_of(&request), json!({"count": 3}));

        let last = approve(&agent, &request, &session, is_streamed).await;
        assert_eq!(seen(&calls), [json!({"count": 3})]);
        assert_eq!(last.response().text(), DONE);
    }
}

#[tokio::test]
async fn test_approved_argument_repair_short_circuit_requires_replacement_approval() {
    let short = from_fn(|call: &mut ToolCall, _| {
        repair(&mut call.arguments);
        call.output = Some(vec![Content::text("handled by middleware")]);
        Box::pin(async { Ok(()) })
    });
    let (tool, calls) = guarded("approved_short_circuit");
    let agent = agent(&tool, &json!({"count_text": "3"}), short);
    let session = Session::new();
    let first = agent.play("count", &session, false).await;
    let first = only_request(&first);
    let second = approve(&agent, &first, &session, false).await;
    let request = only_request(&second);
    assert_eq!(results(&second.response().messages), []);
    assert_eq!(arguments_of(&request), json!({"count": 3}));

    let last = approve(&agent, &request, &session, false).await;
    assert!(is_idle(&calls));
    let expected = [("call-1", "handled by middleware")];
    assert_eq!(results(&last.response().messages), expected);
    assert_eq!(last.response().text(), DONE);
}
