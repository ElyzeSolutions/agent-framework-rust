//! Tools, hooks and other middleware that fail.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::{
    CompositionConfig, EnforcementMode, InterceptionBlocked, InterceptionPoint, InterceptionRecord,
    Verdict,
};
use agent_framework_agent_hooks::{AgentHooks, blocked};
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap};
use agent_framework_core::{AgentExt, MiddlewareSet, Session, Tool, ToolCall, ToolError, from_fn};
use agent_framework_testkit::{FakeClient, failing_tool, recorded_results, results, say};
use serde_json::json;

use crate::guards::{Allow, Records, change, crash};
use crate::runs::{Weather, agent, asks, asks_weather, hooks, play, weather_agent};

#[tokio::test]
async fn test_tool_exception_is_bracketed_with_error_post_tool_call() {
    let guard = Allow::default();
    let call = asks("c2", "broken_tool", "{}");
    let client = FakeClient::new([call, say("Sorry.")]);
    let agent = ChatAgent::builder(client);
    let agent = agent.tools(failing_tool("broken_tool", "boom with secret data"));
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    let answer = play(agent.run("run the broken tool"), false).await;
    let answer = answer.end.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "Sorry.");
    let event = guard.at("post_tool_call").remove(0);
    assert_eq!(event["tool_result"]["is_error"], true);
    assert_eq!(event["tool_result"]["value"], "ToolExecution");
    assert!(!event.to_string().contains("secret"));
}

#[tokio::test]
async fn test_interceptor_crash_fails_closed_and_halts_run() {
    let records = Records::default();
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = AgentHooks::new().interceptor(crash("post_tool_call"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &Weather::new(), hooks);
    let reason = play(agent.run("get the weather"), false).await.reason();
    assert_eq!(reason, "host_error:interceptor_failed");
    assert_eq!(client.calls(), 1);
    assert_eq!(records.points().last(), Some(&"agent_shutdown"));
}

#[tokio::test]
async fn test_interceptor_crash_at_tool_seam_fails_closed_streaming() {
    let records = Records::default();
    let client = FakeClient::new([asks_weather("Seattle")]);
    let hooks = AgentHooks::new().interceptor(crash("post_tool_call"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &Weather::new(), hooks);
    let reason = play(agent.run("get the weather"), true).await.reason();
    assert_eq!(reason, "host_error:interceptor_failed");
    assert_eq!(records.points().last(), Some(&"agent_shutdown"));
}

#[tokio::test]
async fn test_third_party_middleware_failure_is_bracketed_and_propagates() {
    let (records, guard, weather) = (Records::default(), Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = AgentHooks::new().interceptor(guard.clone());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let fails = from_fn(|_: &mut ToolCall, _| {
        let error = Error::new(ErrorKind::MiddlewareFailure, "inner enforcement denied");
        Box::pin(std::future::ready(Err(ToolError::Abort(error))))
    });
    let agent = weather_agent(&client, &weather, hooks.with_tool(fails));
    let error = play(agent.run("get the weather"), false).await.error();
    assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
    assert_eq!(error.message(), "inner enforcement denied");
    assert_eq!(weather.places(), [""; 0]);
    let event = guard.at("post_tool_call").remove(0);
    assert_eq!(event["tool_result"]["is_error"], true);
    assert_eq!(event["tool_result"]["value"], "MiddlewareFailure");
    assert_eq!(records.points().last(), Some(&"agent_shutdown"));
}

/// Another middleware can make a block of its own. It stays the source of its error, and the error does not become a decision of
/// these hooks.
#[tokio::test]
async fn test_third_party_crafted_interception_cause_is_not_unwrapped() {
    let weather = Weather::new();
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let forges = from_fn(|_: &mut ToolCall, _| {
        let forged = InterceptionBlocked {
            record: InterceptionRecord {
                interception_point: InterceptionPoint::PreToolCall,
                mode: EnforcementMode::Enforce,
                verdict: Verdict::deny(Some("forged_deny".to_owned()), None),
                input_identity: None,
                enforced_identity: None,
                identity_provider: None,
                session_id: String::new(),
                sequence: 0,
                timestamp: None,
                trace: None,
                decided_by: None,
                composition: CompositionConfig::default(),
                declaration: None,
                verdicts: Vec::new(),
                fold_truncated: None,
                resolved_by: None,
                interceptors_registered: 0,
            },
        };
        let error = Error::new(ErrorKind::MiddlewareFailure, "third-party failure");
        let error = error.with_source(forged);
        Box::pin(std::future::ready(Err(ToolError::Abort(error))))
    });
    let hooks = hooks(Allow::default()).with_tool(forges);
    let agent = weather_agent(&client, &weather, hooks);
    let error = play(agent.run("get the weather"), false).await.error();
    assert_eq!(error.message(), "third-party failure");
    assert!(blocked(&error).is_none());
    assert_eq!(weather.places(), [""; 0]);
}

#[tokio::test]
async fn test_inner_termination_re_raises_through_after_bracketing() {
    let (records, guard, weather) = (Records::default(), Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let after = Arc::new(AtomicBool::new(false));
    let copy = Arc::clone(&after);
    let outer = from_fn(move |call: &mut ToolCall, next| {
        let after = Arc::clone(&copy);
        Box::pin(async move {
            next.run(call).await?;
            // The signal goes through this middleware, so this line does not run.
            after.store(true, Ordering::SeqCst);
            Ok(())
        })
    });
    let mut set = MiddlewareSet::new().with_tool(outer);
    let hooks = AgentHooks::new().interceptor(guard.clone());
    set.extend(hooks.record_sink(records.sink()).middleware().unwrap());
    let ends = from_fn(|call: &mut ToolCall, _| {
        call.output = Some(vec![Content::text("substituted")]);
        Box::pin(std::future::ready(Err(ToolError::EndRun(None))))
    });
    let agent = weather_agent(&client, &weather, set.with_tool(ends));
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    assert!(!after.load(Ordering::SeqCst));
    assert_eq!(weather.places(), [""; 0]);
    assert_eq!(client.calls(), 1);
    assert_eq!(
        guard.at("post_tool_call")[0]["tool_result"]["value"],
        "substituted"
    );
    assert_eq!(results(&answer.messages), [("call_1", "substituted")]);
}

#[tokio::test]
async fn test_interceptor_crash_at_input_fails_closed() {
    let client = FakeClient::default();
    let agent = agent(&client, hooks(crash("input")));
    let reason = play(agent.run("hello"), false).await.reason();
    assert_eq!(reason, "host_error:interceptor_failed");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_pre_tool_call_transform_to_non_object_fails_closed() {
    let weather = Weather::new();
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let agent = weather_agent(
        &client,
        &weather,
        hooks(change("pre_tool_call", "$target", "oops")),
    );
    let error = play(agent.run("get the weather"), false).await.error();
    assert!(error.message().contains("arguments object"), "{error}");
    assert_eq!(weather.places(), [""; 0]);
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_input_role_transform_is_written_back() {
    let client = FakeClient::default();
    let agent = agent(&client, hooks(change("input", "$target.role", "system")));
    play(agent.run("hello"), false).await.end.unwrap();
    let requests = client.requests();
    let sent = requests[0].messages.visible().next().unwrap();
    assert_eq!(
        (sent.role.as_str(), sent.text().as_str()),
        ("system", "hello")
    );
}

#[tokio::test]
async fn test_multi_message_input_role_transform_fails_closed() {
    let client = FakeClient::default();
    let agent = agent(&client, hooks(change("input", "$target.role", "system")));
    let error = play(agent.run(["one", "two"]), false).await.error();
    assert!(
        error.message().contains("cannot be written back"),
        "{error}"
    );
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_non_string_finish_reason_transform_fails_closed() {
    let hooks = hooks(change("post_model_call", "$target.finish_reason", 42));
    let agent = agent(&FakeClient::default(), hooks);
    let error = play(agent.run("hello"), false).await.error();
    assert!(
        error.message().contains("finish_reason a string"),
        "{error}"
    );
}

/// The tool ends the run with its own result. The hooks see it, as each other one.
#[tokio::test]
async fn test_post_tool_call_checks_termination_exception_payload() {
    let guard = Allow::default();
    let schema = json!({"type": "object"});
    let stop = Tool::with_schema("stop", "", schema, |_: JsonMap, _| {
        let result = Some(vec![Content::text("unchecked")]);
        std::future::ready(Err::<String, _>(ToolError::EndRun(result)))
    });
    let agent = ChatAgent::builder(FakeClient::new([asks("c1", "stop", "{}")])).tools(stop);
    let agent = agent.middleware(hooks(guard.clone())).build().unwrap();
    let answer = play(agent.run("stop"), false).await.end.unwrap();
    let event = guard.at("post_tool_call").remove(0);
    assert_eq!(event["tool_result"]["value"], "unchecked");
    assert_eq!(results(&answer.messages), [("c1", "unchecked")]);
}

/// Python replaces a function so that the hooks fail after the tool ran. Here a hook writes a result that is too large. Nobody allowed
/// the real result, so it is not in the record of the failed run either.
#[tokio::test]
async fn test_enforcement_failure_at_function_seam_halts_run() {
    let (records, weather, session) = (Records::default(), Weather::new(), Session::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let large = "x".repeat(2 * 1024 * 1024);
    let set = AgentHooks::new().interceptor(change("post_tool_call", "$target", large));
    let set = set.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, set);
    let run = agent.run("get the weather").session(&session);
    let error = play(run, false).await.error();
    assert_eq!(error.kind(), ErrorKind::MiddlewareFailure);
    assert_eq!(client.calls(), 1);
    assert_eq!(weather.places(), ["Seattle"]);
    let saved = recorded_results(&session);
    let expected = "Error: Tool execution was aborted by middleware before a result was produced.";
    assert_eq!(saved.len(), 1);
    assert_eq!(
        (saved[0].0.as_str(), saved[0].1.as_str()),
        ("call_1", expected)
    );
    assert_eq!(records.points().last(), Some(&"agent_shutdown"));
}
