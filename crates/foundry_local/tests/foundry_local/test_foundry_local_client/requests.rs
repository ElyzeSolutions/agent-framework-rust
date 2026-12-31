//! Requests and answers.

use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorKind, Message, Role};

use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Delivery, Values};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
use agent_framework_foundry_local::ExtraHeaders;
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

use crate::service::{BOTH, FakeService, MODEL, hello, lazy, run, send, send_all, text};

/// Values of the program for the service, and values for tools, go in different ways.
#[test]
fn test_foundry_local_client_get_response_uses_explicit_runtime_buckets() {
    #[derive(Clone)]
    struct ForTools;
    let server = FakeTransport::new().reply(hello(false));
    let mut headers = HeaderMap::new();
    headers.insert("x-test", HeaderValue::from_static("present"));
    run(async {
        let client = lazy(&FakeService::running(), &server).await;
        let mut request = ChatRequest::new(vec![Message::user("Hi")], ChatOptions::default());
        request.call.values = Values::new().with(ExtraHeaders(headers)).with(ForTools);
        client
            .respond(request.with_delivery(Delivery::Whole))
            .finish()
            .await
            .unwrap();
    });
    let sent = &server.sent()[0];
    assert_eq!(sent.headers["x-test"], "present");
    assert!(sent.call.context.get::<ForTools>().is_some());
    assert!(!String::from_utf8_lossy(&sent.body).contains("ForTools"));
}

#[test]
fn test_foundry_local_request_model_override() {
    let options = ChatOptions {
        model: Some("other-variant:1".to_owned()),
        ..ChatOptions::default()
    };
    for is_streamed in BOTH {
        let server = FakeTransport::new().reply(hello(is_streamed));
        run(async {
            let client = lazy(&FakeService::running(), &server).await;
            send(&client, options.clone(), is_streamed).await.unwrap();
            assert_eq!(client.model(), MODEL);
        });
        assert_eq!(server.bodies()[0]["model"], "other-variant:1");
    }
}

#[test]
fn test_foundry_local_multimodal_request_serialization() {
    let image = Content::uri("https://example.test/image.png", Some("image/png")).unwrap();
    let contents = vec![Content::text("Describe this image"), image];
    let message = Message::new(Role::USER, contents);
    for is_streamed in BOTH {
        let server = FakeTransport::new().reply(text("A red square", is_streamed));
        let answer = run(async {
            let client = lazy(&FakeService::running(), &server).await;
            let messages = vec![message.clone()];
            send_all(&client, messages, ChatOptions::default(), is_streamed).await
        });
        assert_eq!(answer.unwrap().text(), "A red square");
        let image =
            json!({"type": "image_url", "image_url": {"url": "https://example.test/image.png"}});
        let expected = json!([
            {"role": "user", "content": "Describe this image"},
            {"role": "user", "content": [image]},
        ]);
        assert_eq!(server.bodies()[0]["messages"], expected);
    }
}

#[test]
fn test_foundry_local_http_errors_remain_visible() {
    let body = json!({"error": {"message": "native inference failed", "type": "server_error"}});
    for status in [400, 404, 429, 503] {
        for is_streamed in BOTH {
            let status = StatusCode::from_u16(status).unwrap();
            let server = FakeTransport::new().reply(HttpReply::status(status, body.to_string()));
            let service = FakeService::running();
            let answer = run(async {
                let client = lazy(&service, &server).await;
                send(&client, ChatOptions::default(), is_streamed).await
            });
            let error = answer.unwrap_err();
            assert!(error.message().contains("native inference failed"));
            let kinds = [ErrorKind::ChatClient, ErrorKind::ChatClientInvalidRequest];
            assert!(kinds.contains(&error.kind()));
            assert_eq!(service.did("stop"), 0);
        }
    }
}

#[test]
fn test_foundry_local_request_cancellation_preserves_manager() {
    let server = FakeTransport::new()
        .reply(HttpReply::Silent)
        .reply(hello(false));
    let service = FakeService::running();
    run(async {
        let client = lazy(&service, &server).await;
        let other = client.clone();
        let first = tokio::spawn(async move {
            let answer = send(&other, ChatOptions::default(), false).await;
            answer.map(|answer| answer.text())
        });
        while server.sent().is_empty() {
            tokio::task::yield_now().await;
        }
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let answer = send(&client, ChatOptions::default(), false).await;
        assert_eq!(answer.unwrap().text(), "Hello");
    });
    assert_eq!(service.did("stop"), 0);
}

/// In Rust the loop has the middleware: the one of its settings runs around the one of a request.
#[test]
fn test_foundry_local_constructor_and_per_call_middleware() {
    use agent_framework_core::{ChatContext, Middleware, MiddlewareFuture, MiddlewareSet, Next};
    use std::sync::Mutex;
    type Order = Arc<Mutex<Vec<&'static str>>>;
    struct Noting {
        order: Order,
        names: [&'static str; 2],
        set: fn(&mut ChatOptions),
    }
    impl Middleware<ChatContext> for Noting {
        fn handle<'a>(
            &'a self,
            context: &'a mut ChatContext,
            next: Next<'a, ChatContext>,
        ) -> MiddlewareFuture<'a, ChatContext> {
            Box::pin(async move {
                self.order.lock().unwrap().push(self.names[0]);
                (self.set)(&mut context.request.options);
                next.run(context).await?;
                self.order.lock().unwrap().push(self.names[1]);
                Ok(())
            })
        }
    }
    for is_streamed in BOTH {
        let order = Order::default();
        let server = FakeTransport::new().reply(hello(is_streamed));
        let config = LoopConfig {
            middleware: MiddlewareSet::new().with_chat(Noting {
                order: Arc::clone(&order),
                names: ["constructor-before", "constructor-after"],
                set: |options| options.temperature = Some(0.1),
            }),
            ..LoopConfig::default()
        };
        let mut request = LoopRequest::new(vec![Message::user("Hi")], ChatOptions::default());
        request.middleware = MiddlewareSet::new().with_chat(Noting {
            order: Arc::clone(&order),
            names: ["per-call-before", "per-call-after"],
            set: |options| options.top_p = Some(0.5),
        });
        if !is_streamed {
            request = request.with_delivery(Delivery::Whole);
        }
        let answer = run(async {
            let client = lazy(&FakeService::running(), &server).await;
            let client = ToolLoop::new(client, config).unwrap();
            client.run(request).finish().await.unwrap()
        });
        assert_eq!(answer.response.text(), "Hello");
        let expected = [
            "constructor-before",
            "per-call-before",
            "per-call-after",
            "constructor-after",
        ];
        assert_eq!(*order.lock().unwrap(), expected);
        let body = &server.bodies()[0];
        assert_eq!(
            (&body["temperature"], &body["top_p"]),
            (&json!(0.1), &json!(0.5))
        );
    }
}

#[test]
fn test_foundry_local_agent_session_preserves_history() {
    use agent_framework_agent::ChatAgent;
    use agent_framework_core::{AgentExt as _, Session};
    for is_streamed in BOTH {
        let server = FakeTransport::new()
            .reply(text("Remembered", is_streamed))
            .reply(text("LANTERN", is_streamed));
        let answer = run(async {
            let client = lazy(&FakeService::running(), &server).await;
            let agent = ChatAgent::builder(client).instructions("Remember the conversation.");
            let agent = agent.build().unwrap();
            let session = Session::new();
            let mut answer = None;
            for question in ["Remember LANTERN", "What did I say?"] {
                let asked = agent.run(question).session(&session);
                answer = Some(if is_streamed {
                    asked.stream().finish().await.unwrap()
                } else {
                    asked.await.unwrap()
                });
            }
            answer.unwrap()
        });
        assert_eq!(answer.text(), "LANTERN");
        let bodies = server.bodies();
        let expected = [
            ("system", "Remember the conversation."),
            ("user", "Remember LANTERN"),
            ("assistant", "Remembered"),
            ("user", "What did I say?"),
        ];
        let messages = bodies[1]["messages"].as_array().unwrap();
        assert_eq!(messages.len(), expected.len());
        for (message, (role, text)) in messages.iter().zip(expected) {
            assert_eq!(
                (&message["role"], &message["content"]),
                (&json!(role), &json!(text))
            );
        }
    }
}
