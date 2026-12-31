//! Middleware around a tool call, on a client and for one request.

mod test_chat_middleware {
    use std::sync::Mutex;

    use agent_framework_core::types::{Content, FinishReason};
    use agent_framework_core::{ChatContext, MiddlewareSet, Tool, ToolCall, from_fn};
    use agent_framework_testkit::{FakeClient, Play, Reply, answer, options, say, tool, update};

    use super::super::*;

    fn sample_tool() -> Tool {
        tool("sample_tool", &["location"], |arguments| {
            format!(
                "Weather in {}: sunny",
                arguments["location"].as_str().unwrap()
            )
        })
    }

    fn weather_call() -> Content {
        Content::function_call("call_1", "sample_tool", r#"{"location": "Seattle"}"#)
    }

    /// The model calls the tool and answers then.
    fn model() -> FakeClient {
        FakeClient::new([answer(vec![weather_call()]), say("it's sunny!")])
    }

    #[tokio::test]
    async fn test_function_middleware_registration_on_chat_client() {
        let log = Log::default();
        let writer = log.clone();
        let middleware = from_fn(move |call: &mut ToolCall, next| {
            let log = writer.clone();
            Box::pin(async move {
                log.add(format!("before_{}", call.tool().name()));
                next.run(call).await?;
                log.add(format!("after_{}", call.tool().name()));
                Ok(())
            })
        });
        let client = model();
        let play = Play::new(&client, options(&[sample_tool()]));
        let play =
            play.config(|config| config.middleware = MiddlewareSet::new().with_tool(middleware));
        play.whole().await.unwrap();
        assert_eq!(client.calls(), 2);
        assert_eq!(log.lines(), ["before_sample_tool", "after_sample_tool"]);
    }

    #[tokio::test]
    async fn test_run_level_function_middleware() {
        let log = Log::default();
        let client = model();
        let play = Play::new(&client, options(&[sample_tool()]));
        let play = play.middleware(MiddlewareSet::new().with_tool(logs(&log, "run_level")));
        play.whole().await.unwrap();
        assert_eq!(client.calls(), 2);
        assert_eq!(log.lines(), ["run_level_before", "run_level_after"]);
    }

    /// One set for one request: the chat part runs around each model call, and the tool part between them.
    async fn split(client: &FakeClient, is_streamed: bool) -> Option<String> {
        let log = Log::default();
        let writer = log.clone();
        let round = Mutex::new(0);
        let chat = from_fn(move |context: &mut ChatContext, next| {
            let mut round = round.lock().unwrap();
            *round += 1;
            let (round, log) = (*round, writer.clone());
            Box::pin(async move {
                log.add(format!("chat_before_{round}"));
                next.run(context).await?;
                log.add(format!("chat_after_{round}"));
                Ok(())
            })
        });
        let set = MiddlewareSet::new()
            .with_chat(chat)
            .with_tool(logs(&log, "function"));
        let play = Play::new(client, options(&[sample_tool()])).middleware(set);
        let played = play.run(is_streamed).await;
        assert_eq!(client.calls(), 2);
        let expected = [
            "chat_before_1",
            "chat_after_1",
            "function_before",
            "function_after",
            "chat_before_2",
            "chat_after_2",
        ];
        assert_eq!(log.lines(), expected);
        played.response().messages.last().map(Message::text)
    }

    #[tokio::test]
    async fn test_run_level_chat_and_function_middleware_split_per_function_loop_round() {
        let last = split(&model(), false).await;
        assert_eq!(last.unwrap(), "it's sunny!");
    }

    #[tokio::test]
    async fn test_run_level_chat_and_function_middleware_split_per_function_loop_round_streaming() {
        let part = |content, reason| {
            let mut update = update(vec![content]);
            update.finish_reason = Some(reason);
            Reply::Updates(vec![update])
        };
        let client = FakeClient::new([
            part(weather_call(), FinishReason::TOOL_CALLS),
            part(Content::text("it's sunny!"), FinishReason::STOP),
        ]);
        assert_eq!(split(&client, true).await.unwrap(), "it's sunny!");
    }
}
