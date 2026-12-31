//! Tool middleware of an agent.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    Agent, AgentContext, AgentExt, ChatOptions, Middleware, MiddlewareSet, RunRequest, ToolCall,
    Values, from_fn,
};
use agent_framework_testkit::{FakeClient, answer, in_time, results, say};
use serde_json::json;

use super::{Log, call, nested, trace, weather, weather_call};
use crate::support::map;

mod test_chat_agent_function_middleware_with_tools {
    use super::*;

    async fn run(middleware: MiddlewareSet) {
        let client = FakeClient::new([call(), say("Final response")]);
        let agent = ChatAgent::builder(client.clone()).tools(weather());
        let agent = agent.middleware(middleware).build().unwrap();
        let answer = in_time(agent.run("Get weather for Seattle")).await.unwrap();
        assert_eq!(client.calls(), 2);
        let expected = [("call_1", "Weather in \"Seattle\": sunny")];
        assert_eq!(results(&answer.messages), expected);
        let calls = answer.messages[0].contents.iter();
        let names: Vec<_> = calls
            .filter_map(|one| Some(&one.as_function_call()?.name))
            .collect();
        assert_eq!(names, ["sample_tool_function"]);
    }

    #[tokio::test]
    async fn test_class_based_function_middleware_with_tool_calls() {
        let log = Log::default();
        run(MiddlewareSet::new().with_tool(trace("function_middleware", &log))).await;
        assert_eq!(log.take(), nested(&["function_middleware"]));
    }

    #[tokio::test]
    async fn test_function_based_function_middleware_with_tool_calls() {
        let log = Log::default();
        let copy = log.clone();
        let track = from_fn(move |call: &mut ToolCall, next| {
            let log = copy.clone();
            Box::pin(async move {
                log.add("function_middleware_before");
                next.run(call).await?;
                log.add("function_middleware_after");
                Ok(())
            })
        });
        run(MiddlewareSet::new().with_tool(track)).await;
        assert_eq!(log.take(), nested(&["function_middleware"]));
    }

    #[tokio::test]
    async fn test_mixed_agent_and_function_middleware_with_tool_calls() {
        let log = Log::default();
        let middleware = MiddlewareSet::new()
            .with_agent(trace("agent_middleware", &log))
            .with_tool(trace("function_middleware", &log));
        run(middleware).await;
        assert_eq!(
            log.take(),
            nested(&["agent_middleware", "function_middleware"])
        );
    }

    type Captured = Arc<Mutex<Vec<JsonMap>>>;

    /// Writes down the JSON of each tool call.
    fn capture(seen: &Captured) -> impl Middleware<ToolCall> + use<> {
        let seen = Arc::clone(seen);
        from_fn(move |call: &mut ToolCall, next| {
            let values = call.context.values.all_json().clone();
            seen.lock().unwrap().push(values);
            Box::pin(async move { next.run(call).await })
        })
    }

    /// Runs with these values and options, and gives what the middleware saw. The service never sees the values.
    async fn captured(values: Values, options: serde_json::Value, calls: usize) -> Vec<JsonMap> {
        let places = ["Seattle", "Portland"].into_iter().take(calls);
        let places = places.map(|place| weather_call(place, place)).collect();
        let client = FakeClient::new([answer(places), say("Done!")]);
        let seen = Captured::default();
        let agent = ChatAgent::builder(client.clone())
            .tools(weather())
            .middleware(MiddlewareSet::new().with_tool(capture(&seen)));
        let mut request = RunRequest::new("Get weather");
        request.values = values;
        request.options.extra = map(options);
        let agent = agent.build().unwrap();
        in_time(agent.respond(request).finish()).await.unwrap();
        for request in client.requests() {
            assert!(request.options.extra.is_empty());
        }
        seen.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn test_function_middleware_can_access_and_override_custom_kwargs() {
        let seen = Captured::default();
        let change = from_fn(|call: &mut ToolCall, next| {
            let values = call.context.values.all_json_mut();
            assert_eq!(values["custom_param"], "test_value");
            values.insert("temperature".to_owned(), json!(0.9));
            values.insert("new_param".to_owned(), json!("added_by_middleware"));
            Box::pin(async move { next.run(call).await })
        });
        let client = FakeClient::new([call(), say("Function completed")]);
        let middleware = MiddlewareSet::new().with_tool(change);
        let agent = ChatAgent::builder(client).tools(weather());
        let agent = agent.middleware(middleware.with_tool(capture(&seen)));
        let options = ChatOptions {
            extra: map(json!({"additional_function_arguments": {"custom_param": "test_value"}})),
            ..ChatOptions::default()
        };
        // The agent can have such an option too.
        let agent = agent.options(&options).build().unwrap();
        in_time(agent.run("test message")).await.unwrap();
        let expected = map(json!({
            "custom_param": "test_value",
            "temperature": 0.9,
            "new_param": "added_by_middleware",
        }));
        assert_eq!(*seen.lock().unwrap(), [expected]);
    }

    #[tokio::test]
    async fn test_function_invocation_kwargs_available_in_function_middleware() {
        let metadata = json!({"tenant": "acme-corp", "region": "us-west"});
        let values = Values::new()
            .with_json("user_id", "user-456")
            .with_json("session_metadata", metadata.clone());
        let seen = captured(values, json!({}), 1).await;
        let expected = map(json!({"user_id": "user-456", "session_metadata": metadata}));
        assert_eq!(seen, [expected]);
    }

    #[tokio::test]
    async fn test_function_invocation_kwargs_merged_with_additional_function_arguments() {
        let values = Values::new()
            .with_json("user_id", "from-kwargs")
            .with_json("tenant_id", "from-kwargs");
        let more = json!({"user_id": "from-options", "extra_key": "only-in-options"});
        let options = json!({"additional_function_arguments": more});
        let seen = captured(values, options, 1).await;
        let expected = map(json!({
            "user_id": "from-options",
            "tenant_id": "from-kwargs",
            "extra_key": "only-in-options",
        }));
        assert_eq!(seen, [expected]);
    }

    #[tokio::test]
    async fn test_function_invocation_kwargs_consistent_across_multiple_tool_calls() {
        let values = Values::new()
            .with_json("user_id", "user-456")
            .with_json("request_id", "req-001");
        let expected = values.all_json().clone();
        let seen = captured(values, json!({}), 2).await;
        assert_eq!(seen, [expected.clone(), expected]);
    }

    #[tokio::test]
    async fn test_run_without_kwargs_produces_empty_context_kwargs() {
        let seen = captured(Values::new(), json!({}), 1).await;
        assert_eq!(seen, [JsonMap::new()]);
    }
}

/// A guard knows a tool as the object that the caller gave, and takes it out of the run.
#[tokio::test]
async fn test_agent_middleware_observes_and_controls_original_tool_objects() {
    let delete = weather();
    let privileged = delete.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let found = Arc::clone(&seen);
    let guard = from_fn(move |context: &mut AgentContext, next| {
        let tools = &mut context.request.options.tools;
        let before = tools.len();
        tools.retain(|tool| !tool.is_same(&privileged));
        found.lock().unwrap().push(before - tools.len());
        Box::pin(async move { next.run(context).await })
    });
    let client = FakeClient::new([call(), say("done")]);
    let agent = ChatAgent::builder(client).middleware(MiddlewareSet::new().with_agent(guard));
    let agent = agent.build().unwrap();
    in_time(agent.run("hi").tool(delete.clone())).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), [1]);
    assert_eq!(delete.call_count(), 0);
}
