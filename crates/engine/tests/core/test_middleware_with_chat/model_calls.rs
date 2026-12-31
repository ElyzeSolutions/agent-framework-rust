//! Middleware around a model call.

mod test_chat_middleware {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Message, Role};
    use agent_framework_core::{
        ChatContext, ChatOptions, ChatStream, Delivery, Middleware, MiddlewareSet, Values, from_fn,
    };
    use agent_framework_testkit::{FakeClient, Logs as LogReader, Play, options, say};
    use serde_json::json;

    use super::super::*;

    /// Runs one request with the middleware of a client.
    fn play(client: &FakeClient, middleware: impl Middleware<ChatContext> + 'static) -> Play {
        let play = Play::new(client, options(&[]));
        let play =
            play.config(|config| config.middleware = MiddlewareSet::new().with_chat(middleware));
        play.messages(vec![Message::user("test message")])
    }

    #[tokio::test]
    async fn test_class_based_chat_middleware() {
        let log = Log::default();
        let client = FakeClient::default();
        let played = play(&client, logs(&log, "chat_middleware"))
            .run(false)
            .await;
        assert_eq!(played.response().messages[0].role, Role::ASSISTANT);
        let expected = ["chat_middleware_before", "chat_middleware_after"];
        assert_eq!(log.lines(), expected);
    }

    #[tokio::test]
    async fn test_function_based_chat_middleware() {
        let log = Log::default();
        let writer = log.clone();
        let middleware = from_fn(move |context: &mut ChatContext, next| {
            let log = writer.clone();
            Box::pin(async move {
                log.add("before");
                next.run(context).await?;
                log.add("after");
                Ok(())
            })
        });
        let client = FakeClient::default();
        let played = play(&client, middleware).run(false).await;
        assert_eq!(played.response().messages[0].role, Role::ASSISTANT);
        assert_eq!(log.lines(), ["before", "after"]);
    }

    #[tokio::test]
    async fn test_chat_middleware_can_modify_messages() {
        let modify = from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move {
                let messages = &mut context.request.messages;
                let text = messages.entries()[0].message.text();
                messages.replace(0, Message::user(format!("MODIFIED: {text}")));
                next.run(context).await
            })
        });
        let client = FakeClient::default();
        let played = play(&client, modify).run(false).await;
        let text = played.response().text();
        assert!(text.contains("MODIFIED: test message"), "{text}");
    }

    #[tokio::test]
    async fn test_chat_middleware_can_override_response() {
        let answer = from_fn(|context: &mut ChatContext, _| {
            let response = ChatResponse {
                response_id: Some("middleware-response-123".to_owned()),
                ..say("overridden response")
            };
            context.reply = Some(ChatStream::from_response(response));
            Box::pin(std::future::ready(Ok(())))
        });
        let client = FakeClient::default();
        let played = play(&client, answer).run(false).await;
        let response = played.response();
        assert_eq!(response.text(), "overridden response");
        let id = response.response_id.as_deref();
        assert_eq!((id, client.calls()), (Some("middleware-response-123"), 0));
    }

    #[tokio::test]
    async fn test_multiple_chat_middleware_execution_order() {
        let log = Log::default();
        let client = FakeClient::default();
        let play = play(&client, logs(&log, "first"));
        let play = play.config(|config| {
            let second = MiddlewareSet::new().with_chat(logs(&log, "second"));
            config.middleware.extend(second);
        });
        play.whole().await.unwrap();
        let expected = [
            "first_before",
            "second_before",
            "second_after",
            "first_after",
        ];
        assert_eq!(log.lines(), expected);
    }

    #[tokio::test]
    async fn test_chat_middleware_with_streaming() {
        let log = Log::default();
        let writer = log.clone();
        let upper = from_fn(move |context: &mut ChatContext, next| {
            let log = writer.clone();
            Box::pin(async move {
                log.add("before");
                assert_eq!(context.request.delivery, Delivery::Streamed);
                next.run(context).await?;
                context.change_reply(|reply| {
                    reply.map_updates(|mut update| {
                        for content in &mut update.contents {
                            if let Some(text) = content.as_text_content_mut() {
                                text.text = text.text.to_uppercase();
                            }
                        }
                        update
                    })
                });
                log.add("after");
                Ok(())
            })
        });
        let client = FakeClient::default();
        let played = play(&client, upper).stream().await;
        assert!(played.end.is_ok());
        let texts: String = played
            .updates
            .iter()
            .map(ChatResponseUpdate::text)
            .collect();
        assert_eq!(texts, "TEST RESPONSE - TEST MESSAGE");
        assert_eq!(log.lines(), ["before", "after"]);
    }

    /// `hold` is the one way to check an answer before a reader sees it. So there is nothing to warn of.
    #[tokio::test]
    async fn test_chat_result_gate_with_buffer_logs_no_warning() {
        let gate = from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.change_reply(|reply| reply.hold(|_| Ok(())));
                Ok(())
            })
        });
        let log = LogReader::start();
        let client = FakeClient::default();
        let played = play(&client, gate).stream().await;
        assert_eq!(played.response().text(), "test response - test message");
        assert_ne!(played.updates, []);
        assert_eq!(log.warnings(), [""; 0]);
    }

    #[tokio::test]
    async fn test_run_level_middleware_isolation() {
        let count = Arc::new(AtomicU32::new(0));
        let counter = || {
            let count = Arc::clone(&count);
            let middleware = from_fn(move |context: &mut ChatContext, next| {
                count.fetch_add(1, Ordering::Relaxed);
                Box::pin(async move { next.run(context).await })
            });
            MiddlewareSet::new().with_chat(middleware)
        };
        let client = FakeClient::default();
        for (middleware, expected) in [(counter(), 1), (MiddlewareSet::new(), 1), (counter(), 2)] {
            let play = Play::new(&client, options(&[])).middleware(middleware);
            play.whole().await.unwrap();
            assert_eq!(count.load(Ordering::Relaxed), expected);
        }
        assert_eq!(client.calls(), 3);
    }

    /// Values of the program reach the middleware and the client. The middleware itself is not one of them.
    #[tokio::test]
    async fn test_run_level_middleware_is_not_forwarded_to_inner_client() {
        let log = Log::default();
        let writer = log.clone();
        let inspect = from_fn(move |context: &mut ChatContext, next| {
            writer.add(json!(context.request.call.values.all_json()).to_string());
            Box::pin(async move { next.run(context).await })
        });
        let client = FakeClient::new([say("ok")]);
        let play = Play::new(&client, options(&[]))
            .middleware(MiddlewareSet::new().with_chat(inspect))
            .request(|request| request.values = Values::new().with_json("trace_id", "trace-123"));
        assert_eq!(play.whole().await.unwrap().response.text(), "ok");
        assert_eq!(log.lines(), [r#"{"trace_id":"trace-123"}"#]);
        let [request] = client.requests().try_into().unwrap();
        let values = json!(request.call.values.all_json());
        assert_eq!(values, json!({"trace_id": "trace-123"}));
    }

    #[tokio::test]
    async fn test_chat_client_middleware_can_access_and_override_options() {
        let change = from_fn(|context: &mut ChatContext, next| {
            let options = &mut context.request.options;
            assert_eq!(options.temperature, Some(0.7));
            assert_eq!(options.max_tokens, Some(100));
            assert_eq!(options.extra["custom_param"], "test_value");
            options.temperature = Some(0.9);
            options.max_tokens = Some(500);
            let new = "added_by_middleware".into();
            options.extra.insert("new_param".to_owned(), new);
            Box::pin(async move { next.run(context).await })
        });
        let mut given = ChatOptions {
            temperature: Some(0.7),
            max_tokens: Some(100),
            ..ChatOptions::default()
        };
        let custom = "test_value".into();
        given.extra.insert("custom_param".to_owned(), custom);
        let client = FakeClient::default();
        let play = Play::new(&client, given);
        let play = play.middleware(MiddlewareSet::new().with_chat(change));
        play.whole().await.unwrap();
        let options = &client.requests()[0].options;
        assert_eq!(options.temperature, Some(0.9));
        assert_eq!(options.max_tokens, Some(500));
        let expected = json!({"new_param": "added_by_middleware", "custom_param": "test_value"});
        assert_eq!(json!(options.extra), expected);
    }
}
