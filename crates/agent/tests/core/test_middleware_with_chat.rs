//! Chat middleware below an agent. The other tests of the file are at the tool loop.

mod test_chat_middleware {
    use agent_framework_agent::ChatAgent;
    use agent_framework_core::types::{ChatResponse, Content, Role};
    use agent_framework_core::{AgentExt, ChatContext, ChatStream, Halt, MiddlewareSet, from_fn};
    use agent_framework_testkit::{FakeClient, in_time, say, update};

    use crate::test_middleware_with_agent::{Log, nested, trace};

    fn agent(client: &FakeClient, middleware: MiddlewareSet) -> ChatAgent {
        let builder = ChatAgent::builder(client.clone()).middleware(middleware);
        builder.build().unwrap()
    }

    /// Ends the run before the model, with this reply.
    fn terminating(reply: impl Fn() -> ChatStream + Send + Sync + 'static) -> MiddlewareSet {
        MiddlewareSet::new().with_chat(from_fn(move |context: &mut ChatContext, _| {
            context.reply = Some(reply());
            Box::pin(std::future::ready(Err(Halt::Stop)))
        }))
    }

    #[tokio::test]
    async fn test_agent_run_returns_chat_termination_result() {
        let client = FakeClient::default();
        let middleware = terminating(|| ChatStream::from_response(say("terminated response")));
        let agent = agent(&client, middleware);
        let answer = in_time(agent.run("hi")).await.unwrap();
        assert_eq!(answer.text(), "terminated response");
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_agent_run_returns_chat_termination_stream() {
        let client = FakeClient::default();
        let middleware = terminating(|| {
            let text = Content::text("terminated chat stream");
            let updates = vec![update(vec![text])];
            ChatStream::generate(|out| async move {
                for update in &updates {
                    out.send(update.clone()).await;
                }
                ChatResponse::from_updates(updates)
            })
        });
        let agent = agent(&client, middleware);
        let mut stream = agent.run("hi").stream();
        let mut texts = Vec::new();
        in_time(async {
            while let Some(update) = futures_util::StreamExt::next(&mut stream).await {
                let update = update.unwrap();
                if !update.contents.is_empty() {
                    texts.push(update.text());
                }
            }
        })
        .await;
        let answer = in_time(stream.finish()).await.unwrap();
        assert_eq!(texts, ["terminated chat stream"]);
        assert_eq!(answer.text(), "terminated chat stream");
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_chat_agent_with_chat_middleware() {
        let log = Log::default();
        let set = MiddlewareSet::new().with_chat(trace("agent_chat_middleware", &log));
        let agent = agent(&FakeClient::default(), set);
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
        assert_eq!(log.take(), nested(&["agent_chat_middleware"]));
    }

    #[tokio::test]
    async fn test_chat_agent_with_multiple_chat_middleware() {
        let log = Log::default();
        let set = MiddlewareSet::new().with_chat(trace("first", &log));
        let set = set.with_chat(trace("second", &log));
        let agent = agent(&FakeClient::default(), set);
        in_time(agent.run("test message")).await.unwrap();
        assert_eq!(log.take(), nested(&["first", "second"]));
    }
}
