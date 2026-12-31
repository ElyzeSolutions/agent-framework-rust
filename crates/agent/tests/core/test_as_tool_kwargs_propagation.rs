//! `test_as_tool_kwargs_propagation.py`: the values of a run go to the agent inside of a tool.

#[expect(
    clippy::module_inception,
    reason = "the class has the name of its file"
)]
mod test_as_tool_kwargs_propagation {
    use std::sync::{Arc, Mutex};

    use agent_framework_agent::{AgentTool, ChatAgent};
    use agent_framework_core::types::{Content, FunctionCall, JsonMap};
    use agent_framework_core::{AgentContext, MiddlewareSet, Tool, ToolContext, Values, from_fn};
    use agent_framework_testkit::{FakeClient, answer, in_time, say, update};
    use serde_json::{Value, json};

    use crate::support::{map, only_text};

    type Seen = Arc<Mutex<Vec<JsonMap>>>;

    /// An agent whose middleware remembers the values of each run.
    fn agent(name: &str, client: FakeClient, seen: &Seen, tools: Vec<Tool>) -> AgentTool {
        let seen = Arc::clone(seen);
        let capture = from_fn(move |context: &mut AgentContext, next| {
            let values = context.request.values.all_json().clone();
            seen.lock().unwrap().push(values);
            Box::pin(async move { next.run(context).await })
        });
        let mut middleware = MiddlewareSet::default();
        middleware.agent.push(Arc::new(capture));
        let builder = ChatAgent::builder(client).name(name).tools(tools);
        builder.middleware(middleware).build().unwrap().as_tool()
    }

    async fn invoke(tool: AgentTool, arguments: Value, values: Value) -> Vec<Content> {
        let mut context = ToolContext {
            values: Values::new(),
            ..ToolContext::default()
        };
        context.values.all_json_mut().extend(map(values));
        let tool = tool.build().unwrap();
        in_time(tool.invoke(map(arguments), context)).await.unwrap()
    }

    /// The values that the inner agent saw.
    async fn forwarded(values: Value) -> JsonMap {
        let seen = Seen::default();
        let client = FakeClient::new([say("Response from sub-agent")]);
        let tool = agent("sub_agent", client, &seen, Vec::new());
        invoke(tool, json!({"task": "Test delegation"}), values).await;
        let mut seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        seen.remove(0)
    }

    #[tokio::test]
    async fn test_as_tool_forwards_runtime_kwargs() {
        let values = json!({"api_token": "secret-xyz-123", "user_id": "user-456", "session_id": "session-789"});
        assert_eq!(forwarded(values.clone()).await, map(values));
    }

    #[tokio::test]
    async fn test_as_tool_forwards_context_kwargs_verbatim() {
        let seen = Seen::default();
        let client = FakeClient::new([say("Response from sub-agent")]);
        let tool = agent("sub_agent", client.clone(), &seen, Vec::new());
        let values = json!({"api_token": "token-123", "custom_task": "should_be_excluded"});
        let tool = tool.argument("custom_task");
        invoke(tool, json!({"custom_task": "Test task"}), values.clone()).await;
        assert_eq!(seen.lock().unwrap()[0], map(values));
        let request = &client.requests()[0];
        assert_eq!(request.messages.entries()[0].message.text(), "Test task");
    }

    #[tokio::test]
    async fn test_as_tool_nested_delegation_propagates_kwargs() {
        let seen = Seen::default();
        let task = r#"{"task": "Please execute agent_c"}"#;
        let call: Content = FunctionCall::new("call_c_1", "call_c", task).into();
        let client = FakeClient::new([
            answer(vec![call]),
            say("Response from agent_c"),
            say("Response from agent_b"),
        ]);
        let inner = agent("agent_c", client.clone(), &seen, Vec::new());
        let inner = inner.name("call_c").build().unwrap();
        let outer = agent("agent_b", client, &seen, vec![inner]).name("call_b");
        let values = json!({"trace_id": "trace-abc-123", "tenant_id": "tenant-xyz"});
        invoke(outer, json!({"task": "Test cascade"}), values.clone()).await;
        assert_eq!(*seen.lock().unwrap(), [map(values.clone()), map(values)]);
    }

    #[tokio::test]
    async fn test_as_tool_streaming_mode_forwards_kwargs() {
        let seen = Seen::default();
        let client = FakeClient::new([vec![update(vec![Content::text("Streaming response")])]]);
        let updates = Arc::new(Mutex::new(Vec::new()));
        let list = Arc::clone(&updates);
        let tool = agent("sub_agent", client, &seen, Vec::new());
        let tool = tool.on_update(move |update, _| {
            list.lock().unwrap().push(update);
            std::future::ready(())
        });
        let values = json!({"api_key": "streaming-key-999"});
        invoke(tool, json!({"task": "Test streaming"}), values.clone()).await;
        assert_eq!(seen.lock().unwrap()[0], map(values));
        let updates = updates.lock().unwrap();
        let with_contents = updates.iter().filter(|update| !update.contents.is_empty());
        assert_eq!(with_contents.count(), 1);
    }

    #[tokio::test]
    async fn test_as_tool_empty_kwargs_still_works() {
        let seen = Seen::default();
        let client = FakeClient::new([say("Response from agent")]);
        let tool = agent("sub_agent", client, &seen, Vec::new());
        let result = invoke(tool, json!({"task": "Simple task"}), json!({})).await;
        assert_eq!(only_text(&result), "Response from agent");
        assert_eq!(*seen.lock().unwrap(), [JsonMap::new()]);
    }

    #[tokio::test]
    async fn test_as_tool_kwargs_with_chat_options() {
        let values = json!({"temperature": 0.8, "max_tokens": 500, "custom_param": "custom_value"});
        assert_eq!(forwarded(values.clone()).await, map(values));
    }

    #[tokio::test]
    async fn test_as_tool_kwargs_isolated_per_invocation() {
        let seen = Seen::default();
        let client = FakeClient::new([say("First response"), say("Second response")]);
        let tool = agent("sub_agent", client, &seen, Vec::new());
        let first = json!({"session_id": "session-1", "api_token": "token-1"});
        let second = json!({"session_id": "session-2", "api_token": "token-2"});
        invoke(tool.clone(), json!({"task": "First task"}), first.clone()).await;
        invoke(tool, json!({"task": "Second task"}), second.clone()).await;
        assert_eq!(*seen.lock().unwrap(), [map(first), map(second)]);
    }

    #[tokio::test]
    async fn test_as_tool_forwards_conversation_id_from_context_kwargs() {
        let values = json!({"conversation_id": "conv-parent-456", "api_token": "secret-xyz-123", "user_id": "user-456"});
        assert_eq!(forwarded(values.clone()).await, map(values));
    }
}
