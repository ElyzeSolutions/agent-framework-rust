//! Middleware of an agent changes the answer of a run. The other tests of the file are at the tool loop.

mod test_result_override_middleware {
    use agent_framework_agent::ChatAgent;
    use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Role};
    use agent_framework_core::{
        Agent, AgentContext, AgentExt as _, AgentStream, MiddlewareSet, from_fn,
    };
    use agent_framework_testkit::{FakeClient, in_time, say, update};

    use crate::support::assistant;

    fn asks(context: &AgentContext, text: &str) -> bool {
        let mut input = context.request.input.iter();
        input.any(|message| message.text().contains(text))
    }

    #[tokio::test]
    async fn test_chat_agent_middleware_response_override() {
        let client = FakeClient::new((0..2).map(|_| say("test response")));
        let change = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                if asks(context, "special") {
                    // Without this, nobody reads the first answer, and the model does not run at all.
                    context.response().await?;
                    let answer = AgentResponse::new(vec![assistant("Special response!")]);
                    context.reply = Some(AgentStream::from_response(answer));
                }
                Ok(())
            })
        });
        let agent = ChatAgent::builder(client.clone())
            .middleware(MiddlewareSet::new().with_agent(change))
            .build()
            .unwrap();
        for (calls, (input, expected)) in [
            ("Give me a special response", "Special response!"),
            ("Normal request", "test response"),
        ]
        .into_iter()
        .enumerate()
        {
            let answer = in_time(agent.run(input)).await.unwrap();
            assert_eq!(answer.messages[0].text(), expected);
            assert_eq!(client.calls(), calls + 1);
        }
    }

    /// The texts of all updates of a run.
    async fn read(agent: &impl Agent, input: &str) -> Vec<String> {
        in_time(async {
            let mut stream = agent.run(input).stream();
            let mut texts = Vec::new();
            while let Some(update) = stream.next().await {
                let update = update.unwrap();
                if !update.contents.is_empty() {
                    texts.push(update.text());
                }
            }
            texts
        })
        .await
    }

    #[tokio::test]
    async fn test_chat_agent_middleware_streaming_override() {
        let normal = ["test streaming response ", "another update"];
        let updates = normal.map(|text| update(vec![Content::text(text)]));
        let client = FakeClient::new([updates.to_vec()]);
        let change = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                if !asks(context, "custom stream") {
                    return next.run(context).await;
                }
                context.reply = Some(AgentStream::generate(|out| async move {
                    for text in ["Custom", " streaming", " response!"] {
                        let update = AgentResponseUpdate {
                            role: Some(Role::ASSISTANT),
                            contents: vec![Content::text(text)],
                            ..AgentResponseUpdate::default()
                        };
                        out.send(update).await;
                    }
                    Ok(AgentResponse::new(vec![assistant(
                        "Custom streaming response!",
                    )]))
                }));
                Ok(())
            })
        });
        let agent = ChatAgent::builder(client.clone())
            .middleware(MiddlewareSet::new().with_agent(change))
            .build()
            .unwrap();
        let custom = read(&agent, "Give me a custom stream").await;
        assert_eq!(custom, ["Custom", " streaming", " response!"]);
        assert_eq!(client.calls(), 0);
        assert_eq!(read(&agent, "Normal streaming request").await, normal);
        assert_eq!(client.calls(), 1);
    }
}
