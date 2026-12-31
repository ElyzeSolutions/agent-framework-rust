//! Chat middleware of an agent.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Message, Result, Role};
use agent_framework_core::{
    AgentContext, AgentExt, BoxFuture, ChatContext, ChatOptions, ChatStream, ContextProvider,
    Delivery, Halt, MiddlewareSet, Turn, from_fn,
};
use agent_framework_testkit::{FakeClient, in_time, say, update};
use serde_json::json;

use super::{Log, call, nested, trace, weather};
use crate::support::map;

fn agent(client: &FakeClient, middleware: MiddlewareSet) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone()).tools(weather());
    builder.middleware(middleware).build().unwrap()
}

mod test_chat_agent_chat_middleware {
    use super::*;

    #[tokio::test]
    async fn test_class_based_chat_middleware_with_chat_agent() {
        let log = Log::default();
        let client = FakeClient::new([say("test response")]);
        let middleware = MiddlewareSet::new().with_chat(trace("chat_middleware", &log));
        let answer = in_time(agent(&client, middleware).run("test message")).await;
        let answer = answer.unwrap();
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
        assert_eq!(answer.text(), "test response");
        assert_eq!(log.take(), nested(&["chat_middleware"]));
    }

    #[tokio::test]
    async fn test_function_based_chat_middleware_with_chat_agent() {
        let log = Log::default();
        let client = FakeClient::new([say("test response")]);
        let copy = log.clone();
        let track = from_fn(move |context: &mut ChatContext, next| {
            let log = copy.clone();
            Box::pin(async move {
                log.add("chat_middleware_before");
                next.run(context).await?;
                log.add("chat_middleware_after");
                Ok(())
            })
        });
        let agent = agent(&client, MiddlewareSet::new().with_chat(track));
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!(answer.text(), "test response");
        assert_eq!(log.take(), nested(&["chat_middleware"]));
    }

    #[tokio::test]
    async fn test_chat_middleware_can_modify_messages() {
        let client = FakeClient::default();
        let change = from_fn(|context: &mut ChatContext, next| {
            let messages = &mut context.request.messages;
            let text = messages.entries()[0].message.text();
            messages.replace(0, Message::user(format!("MODIFIED: {text}")));
            Box::pin(async move { next.run(context).await })
        });
        let agent = agent(&client, MiddlewareSet::new().with_chat(change));
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert!(answer.text().contains("MODIFIED: test message"));
    }

    /// Answers in the place of the model.
    fn instead(text: &'static str) -> MiddlewareSet {
        MiddlewareSet::new().with_chat(from_fn(move |context: &mut ChatContext, _| {
            let mut answer = say(text);
            answer.response_id = Some("middleware-response-123".to_owned());
            context.reply = Some(ChatStream::from_response(answer));
            Box::pin(std::future::ready(Err(Halt::Stop)))
        }))
    }

    #[tokio::test]
    async fn test_chat_middleware_can_override_response() {
        let client = FakeClient::default();
        let agent = agent(&client, instead("overridden response"));
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!(answer.text(), "overridden response");
        let id = answer.response_id.as_deref();
        assert_eq!(id, Some("middleware-response-123"));
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_multiple_chat_middleware_execution_order() {
        let log = Log::default();
        let middleware = MiddlewareSet::new()
            .with_chat(trace("first", &log))
            .with_chat(trace("second", &log));
        let agent = agent(&FakeClient::default(), middleware);
        in_time(agent.run("test message")).await.unwrap();
        assert_eq!(log.take(), nested(&["first", "second"]));
    }

    #[tokio::test]
    async fn test_chat_middleware_with_streaming() {
        let log = Log::default();
        let part = |text: &str| update(vec![text.into()]);
        let client = FakeClient::new([vec![part("Stream"), part(" response")]]);
        let look = from_fn(|context: &mut ChatContext, next| {
            assert_eq!(context.request.delivery, Delivery::Streamed);
            Box::pin(async move { next.run(context).await })
        });
        let middleware = MiddlewareSet::new().with_chat(trace("streaming_chat", &log));
        let agent = agent(&client, middleware.with_chat(look));
        let answer = in_time(agent.run("test message").stream().finish()).await;
        assert_eq!(answer.unwrap().text(), "Stream response");
        assert_eq!(log.take(), nested(&["streaming_chat"]));
    }

    #[tokio::test]
    async fn test_chat_middleware_termination_before_execution() {
        let log = Log::default();
        let client = FakeClient::default();
        let mut middleware = MiddlewareSet::new().with_chat(trace("middleware", &log));
        middleware.extend(instead("Terminated by middleware"));
        let answer = in_time(agent(&client, middleware).run("test message")).await;
        assert_eq!(answer.unwrap().text(), "Terminated by middleware");
        assert_eq!(log.take(), ["middleware_before"]);
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_chat_middleware_termination_after_execution() {
        let log = Log::default();
        let client = FakeClient::new([say("test response")]);
        let stop = from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                Err(Halt::Stop)
            })
        });
        let middleware = MiddlewareSet::new().with_chat(stop);
        let middleware = middleware.with_chat(trace("middleware", &log));
        let answer = in_time(agent(&client, middleware).run("test message")).await;
        assert_eq!(answer.unwrap().text(), "test response");
        assert_eq!(log.take(), nested(&["middleware"]));
    }

    fn all_kinds(log: &Log) -> MiddlewareSet {
        MiddlewareSet::new()
            .with_chat(trace("chat_middleware", log))
            .with_tool(trace("function_middleware", log))
            .with_agent(trace("agent_middleware", log))
    }

    #[tokio::test]
    async fn test_combined_middleware() {
        let log = Log::default();
        let agent = agent(&FakeClient::default(), all_kinds(&log));
        in_time(agent.run("test")).await.unwrap();
        assert_eq!(log.take(), nested(&["agent_middleware", "chat_middleware"]));
    }

    #[tokio::test]
    async fn test_combined_middleware_with_tool_loop() {
        let log = Log::default();
        let client = FakeClient::new([call(), say("Final response")]);
        let agent = agent(&client, all_kinds(&log));
        let answer = in_time(agent.run("test")).await.unwrap();
        assert_eq!(client.calls(), 2);
        assert_eq!(answer.messages.last().unwrap().text(), "Final response");
        let mut expected = vec!["agent_middleware_before".to_owned()];
        for name in ["chat_middleware", "function_middleware", "chat_middleware"] {
            expected.extend(nested(&[name]));
        }
        expected.push("agent_middleware_after".to_owned());
        assert_eq!(log.take(), expected);
    }

    struct Provider(Log);

    impl ContextProvider for Provider {
        fn id(&self) -> &'static str {
            "provider-middleware"
        }

        fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
            turn.add_chat_middleware(trace("provider_chat", &self.0));
            turn.add_tool_middleware(trace("provider_function", &self.0));
            Box::pin(std::future::ready(Ok(())))
        }
    }

    #[tokio::test]
    async fn test_provider_added_chat_and_function_middleware_are_forwarded() {
        let log = Log::default();
        let client = FakeClient::new([call(), say("Final response")]);
        let of_agent = MiddlewareSet::new()
            .with_chat(trace("constructor_chat", &log))
            .with_tool(trace("constructor_function", &log));
        let of_run = MiddlewareSet::new()
            .with_chat(trace("run_chat", &log))
            .with_tool(trace("run_function", &log));
        let agent = agent(&client, of_agent).to_builder();
        let agent = agent.provider(Provider(log.clone())).build().unwrap();
        let run = agent.run("Get weather for Seattle").middleware(of_run);
        let answer = in_time(run).await.unwrap();
        assert_eq!(client.calls(), 2);
        assert_eq!(answer.messages.last().unwrap().text(), "Final response");
        let chat = nested(&["constructor_chat", "run_chat", "provider_chat"]);
        let tool = nested(&["constructor_function", "run_function", "provider_function"]);
        assert_eq!(log.take(), [chat.clone(), tool, chat].concat());
    }

    #[tokio::test]
    async fn test_agent_middleware_can_access_and_override_options() {
        let client = FakeClient::default();
        let change = from_fn(|context: &mut AgentContext, next| {
            let options = &mut context.request.options;
            assert_eq!(
                (options.temperature, options.max_tokens),
                (Some(0.7), Some(100))
            );
            assert_eq!(options.extra["custom_param"], "test_value");
            options.temperature = Some(0.9);
            options.max_tokens = Some(500);
            let new = json!("added_by_middleware");
            options.extra.insert("new_param".to_owned(), new);
            Box::pin(async move { next.run(context).await })
        });
        let agent = agent(&client, MiddlewareSet::new().with_agent(change));
        let options = ChatOptions {
            temperature: Some(0.7),
            max_tokens: Some(100),
            extra: map(json!({"custom_param": "test_value"})),
            ..ChatOptions::default()
        };
        in_time(agent.run("test message").options(options))
            .await
            .unwrap();
        let sent = client.requests().remove(0).options;
        assert_eq!((sent.temperature, sent.max_tokens), (Some(0.9), Some(500)));
        let expected = json!({"custom_param": "test_value", "new_param": "added_by_middleware"});
        assert_eq!(sent.extra, map(expected));
    }
}
