//! Calls of the program that wait until the host has answered its own calls.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    MiddlewareSet, Session, Tool, ToolCall, ToolContext, ToolMode, from_fn, keys,
};
use agent_framework_testkit::{
    AgentPlayed, FakeAgent, FakeClient, ManualClock, answer, restored, results, say,
};
use serde_json::{Value, json};

use super::super::empty_call;
use super::{
    DONE, asked, exchange, guarded, host_result, host_tool, is_idle, is_settled, local_call, seen,
    spy, stored, user, yes,
};

const PAUSE: &str = "pending_mixed_pause_batch";

/// The model calls the host and the program in one answer, and then says `done`.
fn host_and_local() -> FakeClient {
    let calls = vec![
        empty_call("host", "host_func"),
        empty_call("local", "local_func"),
    ];
    FakeClient::new([answer(calls), say(DONE)])
}

/// An agent with the tool of the host and this one.
fn agent(client: &FakeClient, tool: &Tool) -> FakeAgent {
    FakeAgent::new(client, &[host_tool("host_func"), tool.clone()])
}

/// The answer of the host for the first call that waits.
fn from_host(played: &AgentPlayed) -> Content {
    let requests = played.requests();
    let mut calls = requests.iter().filter_map(Content::as_function_call);
    let call = calls.next().unwrap();
    host_result(call.id.as_deref(), &call.call_id, "host result")
}

/// The counters that wait beside the batch.
fn waiting_budget(session: &Session) -> Value {
    stored(session)[PAUSE]["deferred_budget_state"].clone()
}

#[tokio::test]
async fn test_mixed_declaration_only_batch_defers_siblings_until_all_host_results() {
    for is_streamed in [false, true] {
        let order: Arc<Mutex<Vec<&str>>> = Arc::default();
        let local = |name: &'static str| {
            let order = Arc::clone(&order);
            let run = move |_: JsonMap, _: ToolContext| {
                order.lock().unwrap().push(name);
                std::future::ready(format!("{name} result"))
            };
            Tool::with_schema(name, "", json!({"type": "object"}), run)
        };
        let host = |id: &str| local_call(id, "shared-host", "host_func", json!({}));
        let client = FakeClient::new([
            answer(vec![
                host("host-1"),
                empty_call("first", "first"),
                host("host-2"),
                empty_call("second", "second"),
            ]),
            say(DONE),
            say("replayed"),
        ]);
        let tools = [host_tool("host_func"), local("first"), local("second")];
        let agent = FakeAgent::new(&client, &tools).config(|config| {
            config.is_parallel = false;
            config.limits.time = Some(Duration::from_secs(100));
        });
        let session = Session::new();
        let first = agent.play("run everything", &session, false).await;
        let requests = first.requests();
        let calls = requests.iter().filter_map(Content::as_function_call);
        let ids: Vec<_> = calls.filter_map(|call| call.id.as_deref()).collect();
        assert_eq!(ids, ["host-1", "host-2"]);
        assert!(!session.contains(keys::BUDGET));
        let budget = waiting_budget(&session);
        assert_eq!(budget["attempt_count"], 1);
        assert_eq!(budget.get("start_time"), None);

        let one = host_result(Some("host-1"), "shared-host", "first host result");
        let partial = agent.play(vec![user(vec![one])], &session, false).await;
        assert_eq!(partial.response().messages, []);
        assert!(order.lock().unwrap().is_empty());
        assert!(!session.contains(keys::BUDGET));

        let session = restored(&session);
        let two = host_result(Some("host-2"), "shared-host", "second host result");
        let input = vec![user(vec![two])];
        let last = agent.play(input.clone(), &session, is_streamed).await;
        assert_eq!(last.response().text(), DONE);
        assert_eq!(*order.lock().unwrap(), ["first", "second"]);
        let sent: Vec<_> = exchange(&client);
        let sent: Vec<_> = sent.iter().filter(|line| !line.ends_with("()")).collect();
        let expected = [
            "first host result",
            "first result",
            "second host result",
            "second result",
        ];
        assert_eq!(sent, expected);
        assert!(!session.contains(keys::BUDGET));
        assert_eq!(stored(&session)[PAUSE], Value::Null);

        let again = agent.play(input, &session, is_streamed).await;
        assert_eq!(again.response().text(), "replayed");
        assert_eq!(order.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn test_mixed_declaration_only_deferred_call_keeps_ordinary_middleware_semantics() {
    let observed: Arc<Mutex<Vec<JsonMap>>> = Arc::default();
    let log = Arc::clone(&observed);
    let repair = from_fn(move |call: &mut ToolCall, next| {
        log.lock().unwrap().push(call.arguments.clone());
        let text = call.arguments.remove("count_text").unwrap();
        let count: i64 = text.as_str().unwrap().parse().unwrap();
        call.arguments.insert("count".to_owned(), json!(count));
        Box::pin(async move { next.run(call).await })
    });
    let call = Content::function_call("count", "count_items", r#"{"count_text": "3"}"#);
    let calls = answer(vec![empty_call("host", "host_func"), call]);
    let client = FakeClient::new([calls, say(DONE)]);
    let (tool, calls) = spy("count_items");
    let agent = agent(&client, &tool);
    let agent = agent.middleware(MiddlewareSet::new().with_tool(repair));
    let session = Session::new();
    let first = agent.play("run both", &session, false).await;
    let input = vec![user(vec![from_host(&first)])];
    let last = agent.play(input, &session, false).await;
    assert_eq!(last.response().text(), DONE);
    let observed = json!(*observed.lock().unwrap());
    assert_eq!(observed, json!([{"count_text": "3"}]));
    assert_eq!(seen(&calls), [json!({"count": 3})]);
    assert_eq!(last.requests(), []);
}

#[tokio::test]
async fn test_mixed_declaration_only_deferred_call_reclassifies_changed_approval_policy() {
    let client = host_and_local();
    let (old, old_calls) = spy("local_func");
    let (new, new_calls) = guarded("local_func");
    let session = Session::new();
    let old_agent = agent(&client, &old);
    let first = old_agent.play("run both", &session, false).await;
    let input = vec![user(vec![from_host(&first)])];
    let agent = agent(&client, &new);
    let second = agent.play(input, &session, false).await;
    let request = asked(&second.response().messages).remove(0);
    assert!(is_idle(&old_calls) && is_idle(&new_calls));

    let last = agent.play(vec![user(vec![yes(&request)])], &session, false);
    assert_eq!(last.await.response().text(), DONE);
    assert!(is_idle(&old_calls));
    assert_eq!(seen(&new_calls).len(), 1);
}

/// The person decides after the time of the run is over.
#[tokio::test]
async fn test_mixed_declaration_only_budget_survives_reclassification_to_approval() {
    let client = host_and_local();
    let clock = ManualClock::new();
    let limited = |tool: &Tool| {
        agent(&client, tool).config(|config| {
            config.limits.time = Some(Duration::from_secs(5));
            config.clock = Arc::new(clock.clone());
        })
    };
    let session = Session::new();
    let old_agent = limited(&spy("local_func").0);
    let first = old_agent.play("run both", &session, false).await;
    let input = vec![user(vec![from_host(&first)])];
    let (new, calls) = guarded("local_func");
    let agent = limited(&new);
    let second = agent.play(input, &session, false).await;
    let request = asked(&second.response().messages).remove(0);
    let budget: Value = session.get(keys::BUDGET).unwrap().unwrap();
    assert_eq!(budget.get("start_time"), None);
    assert!(budget["elapsed_seconds"].is_number());

    let session = restored(&session);
    clock.advance(Duration::from_secs(6));
    let input = vec![user(vec![yes(&request)])];
    let last = agent.play(input, &session, false).await;
    assert!(is_idle(&calls));
    assert_ne!(last.response().text(), "");
    let requests = client.requests();
    assert_eq!(requests.len(), 2);
    let choice = requests[1].options.tool_choice.as_ref();
    assert_eq!(choice.unwrap().mode(), ToolMode::None);
    assert!(!session.contains(keys::BUDGET));
}

#[tokio::test]
async fn test_mixed_declaration_only_deferred_call_does_not_execute_removed_tool() {
    let client = host_and_local();
    let (tool, calls) = spy("local_func");
    let session = Session::new();
    let old_agent = agent(&client, &tool);
    let first = old_agent.play("run both", &session, false).await;
    let input = vec![user(vec![from_host(&first)])];
    let agent = agent(&client, &spy("other_func").0);
    let last = agent.play(input, &session, false).await;
    assert_eq!(last.response().text(), DONE);
    assert!(is_idle(&calls));
    let contents = last.response().messages.iter().flat_map(|m| &m.contents);
    let mut results = contents.filter_map(Content::as_function_result);
    let result = results.find(|result| result.call_id == "local").unwrap();
    assert!(result.exception.is_some());
}

#[tokio::test]
async fn test_mixed_declaration_only_budget_is_process_portable_without_approval_middleware() {
    for is_streamed in [false, true] {
        let client = host_and_local();
        let clock = ManualClock::new();
        let (tool, calls) = spy("local_func");
        let agent = agent(&client, &tool).config(|config| {
            config.limits.time = Some(Duration::from_secs(5));
            config.clock = Arc::new(clock.clone());
        });
        let session = Session::new();
        // In Python the loop itself puts this value into the counters. Here it belongs to the tools, and the loop keeps it.
        let bytes = json!({"limit_bytes": 512, "retained_bytes": 128});
        let counters = json!({"_function_result_payload_budget": bytes});
        session.set(keys::BUDGET, counters);
        let first = agent.play("run both", &session, false).await;
        let budget = waiting_budget(&session);
        assert_eq!(budget.get("start_time"), None);
        assert_eq!(budget["attempt_count"], 1);
        assert_eq!(budget["_function_result_payload_budget"], bytes);

        // Another process with another clock: only the time of the day goes on.
        let session = restored(&session);
        clock.advance(Duration::from_secs(6));
        let input = vec![user(vec![from_host(&first)])];
        let last = agent.play(input, &session, is_streamed).await;
        assert!(is_idle(&calls));
        let messages = &last.response().messages;
        assert_eq!(results(messages)[0].0, "local");
        let contents = messages.iter().flat_map(|message| &message.contents);
        let mut limits = contents.filter_map(|content| {
            let result = content.as_function_result()?;
            result.exception.as_deref()
        });
        assert_eq!(limits.next(), Some("FunctionInvocationLimit"));
        let streamed = last.updates.iter().flat_map(|update| &update.contents);
        let streamed = streamed.filter_map(Content::as_function_result);
        assert_eq!(streamed.count(), usize::from(is_streamed));
        assert_eq!(stored(&session)[PAUSE], Value::Null);
        assert!(is_settled(&session));
    }
}
