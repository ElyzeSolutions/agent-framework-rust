//! Agent middleware around a run.

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, Message, Role};
use agent_framework_core::{
    AgentContext, AgentExt, AgentStream, Delivery, Halt, MiddlewareSet, from_fn,
};
use agent_framework_testkit::{FakeClient, Logs, in_time, say, update};
use futures_util::StreamExt;

use super::{Log, nested, trace};

fn agent(client: &FakeClient, middleware: MiddlewareSet) -> ChatAgent {
    let builder: ChatAgentBuilder = ChatAgent::builder(client.clone());
    builder.middleware(middleware).build().unwrap()
}

/// A client that answers in two parts.
fn in_parts() -> FakeClient {
    let part = |text: &str| update(vec![text.into()]);
    FakeClient::new([vec![part("Streaming"), part(" response")]])
}

async fn read(mut stream: AgentStream) -> Vec<String> {
    let mut texts = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        texts.push(update.unwrap().text());
    }
    texts.retain(|text| !text.is_empty());
    texts
}

mod test_chat_agent_class_based_middleware {
    use super::*;

    #[tokio::test]
    async fn test_agent_run_returns_termination_result() {
        let client = FakeClient::default();
        let stop = from_fn(|context: &mut AgentContext, _| {
            let text = Message::assistant("terminated response");
            let answer = AgentResponse::new(vec![text]);
            context.reply = Some(AgentStream::from_response(answer));
            Box::pin(std::future::ready(Err(Halt::Stop)))
        });
        let agent = agent(&client, MiddlewareSet::new().with_agent(stop));
        let answer = in_time(agent.run("hi")).await.unwrap();
        assert_eq!(answer.text(), "terminated response");
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_agent_run_returns_termination_stream() {
        let client = FakeClient::default();
        let stop = from_fn(|context: &mut AgentContext, _| {
            let update = AgentResponseUpdate {
                contents: vec!["terminated stream".into()],
                ..AgentResponseUpdate::default()
            };
            let updates = futures_util::stream::iter([Ok::<_, Error>(update)]);
            let stream = AgentStream::from_updates(updates, AgentResponse::from_updates);
            context.reply = Some(stream);
            Box::pin(std::future::ready(Err(Halt::Stop)))
        });
        let agent = agent(&client, MiddlewareSet::new().with_agent(stop));
        assert_eq!(read(agent.run("hi").stream()).await, ["terminated stream"]);
        let answer = in_time(agent.run("hi").stream().finish()).await.unwrap();
        assert_eq!(answer.text(), "terminated stream");
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_class_based_agent_middleware_with_chat_agent() {
        let log = Log::default();
        let client = FakeClient::new([say("test response")]);
        let middleware = MiddlewareSet::new().with_agent(trace("agent_middleware", &log));
        let agent = agent(&client, middleware);
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
        assert_eq!(answer.text(), "test response");
        assert_eq!(log.take(), nested(&["agent_middleware"]));
    }

    #[tokio::test]
    async fn test_class_based_function_middleware_with_chat_agent_supported_client() {
        let log = Log::default();
        let client = FakeClient::default();
        let middleware = MiddlewareSet::new().with_tool(trace("function_middleware", &log));
        let agent = agent(&client, middleware);
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!((answer.messages.len(), client.calls()), (1, 1));
        assert_eq!(log.take(), [""; 0]);
    }
}

mod test_chat_agent_function_based_middleware {
    use super::*;

    /// Python gives no answer at all. Here the answer is empty, so a caller needs no extra check.
    #[tokio::test]
    async fn test_agent_middleware_with_pre_termination() {
        let log = Log::default();
        let client = FakeClient::default();
        let copy = log.clone();
        let stop = from_fn(move |_: &mut AgentContext, _| {
            copy.add("middleware_before");
            Box::pin(std::future::ready(Err(Halt::Stop)))
        });
        let agent = agent(&client, MiddlewareSet::new().with_agent(stop));
        let input = vec![Message::user("message1"), Message::user("message2")];
        let answer = in_time(agent.run(input)).await.unwrap();
        assert_eq!(answer.messages, []);
        assert_eq!(log.take(), ["middleware_before"]);
        assert_eq!(client.calls(), 0);
    }

    #[tokio::test]
    async fn test_agent_middleware_with_post_termination() {
        let log = Log::default();
        let client = FakeClient::new([say("test response")]);
        let stop = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                Err(Halt::Stop)
            })
        });
        let middleware = MiddlewareSet::new().with_agent(trace("outer", &log));
        let agent = agent(&client, middleware.with_agent(stop));
        let input = vec![Message::user("message1"), Message::user("message2")];
        let answer = in_time(agent.run(input)).await.unwrap();
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.text(), "test response");
        // The signal goes through the outer middleware too, so its code after `next` does not run.
        assert_eq!(log.take(), ["outer_before"]);
        assert_eq!(client.calls(), 1);
    }

    #[tokio::test]
    async fn test_function_based_agent_middleware_with_chat_agent() {
        let log = Log::default();
        let client = FakeClient::new([say("test response")]);
        let copy = log.clone();
        let track = from_fn(move |context: &mut AgentContext, next| {
            let log = copy.clone();
            Box::pin(async move {
                log.add("agent_function_before");
                next.run(context).await?;
                log.add("agent_function_after");
                Ok(())
            })
        });
        let agent = agent(&client, MiddlewareSet::new().with_agent(track));
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!(answer.text(), "test response");
        assert_eq!(client.calls(), 1);
        assert_eq!(log.take(), nested(&["agent_function"]));
    }

    #[tokio::test]
    async fn test_function_based_function_middleware_with_supported_client() {
        let log = Log::default();
        let client = FakeClient::default();
        let copy = log.clone();
        let track = from_fn(move |call, next| {
            copy.add("function_function_before");
            Box::pin(async move { next.run(call).await })
        });
        let agent = agent(&client, MiddlewareSet::new().with_tool(track));
        let answer = in_time(agent.run("test message")).await.unwrap();
        assert_eq!((answer.messages.len(), client.calls()), (1, 1));
        assert_eq!(log.take(), [""; 0]);
    }
}

mod test_chat_agent_streaming_middleware {
    use super::*;

    /// A middleware that writes down how the caller reads the answer.
    fn flags(log: &Log) -> MiddlewareSet {
        let log = log.clone();
        MiddlewareSet::new().with_agent(from_fn(move |context: &mut AgentContext, next| {
            log.add(format!("{:?}", context.request.delivery));
            Box::pin(async move { next.run(context).await })
        }))
    }

    #[tokio::test]
    async fn test_agent_middleware_with_streaming() {
        let (log, seen) = (Log::default(), Log::default());
        let client = in_parts();
        let middleware = flags(&seen).with_agent(trace("middleware", &log));
        let agent = agent(&client, middleware);
        let texts = read(agent.run("test message").stream()).await;
        assert_eq!(texts, ["Streaming", " response"]);
        assert_eq!(client.calls(), 1);
        assert_eq!(log.take(), nested(&["middleware"]));
        assert_eq!(seen.take(), [format!("{:?}", Delivery::Streamed)]);
    }

    #[tokio::test]
    async fn test_non_streaming_vs_streaming_flag_validation() {
        let seen = Log::default();
        let agent = agent(&FakeClient::default(), flags(&seen));
        in_time(agent.run("test message")).await.unwrap();
        read(agent.run("test message").stream()).await;
        assert_eq!(seen.take(), ["Whole", "Streamed"]);
    }

    /// Reads a stream behind a check. The reader gets all updates, and nobody warns.
    async fn read_checked(middleware: MiddlewareSet) {
        let logs = Logs::start();
        let agent = agent(&in_parts(), middleware);
        let texts = read(agent.run("test message").stream()).await;
        assert_eq!(texts, ["Streaming", " response"]);
        assert_eq!(logs.warnings(), [""; 0]);
    }

    #[tokio::test]
    async fn test_result_gate_with_buffer_logs_no_warning() {
        let check = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.change_reply(|reply| reply.hold(|_| Ok(())));
                Ok(())
            })
        });
        read_checked(MiddlewareSet::new().with_agent(check)).await;
    }

    #[tokio::test]
    async fn test_direct_stream_gate_with_direct_buffer_logs_no_warning() {
        let check = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                let reply = context.reply.take().map(|reply| reply.hold(|_| Ok(())));
                context.reply = reply;
                Ok(())
            })
        });
        read_checked(MiddlewareSet::new().with_agent(check)).await;
    }

    #[tokio::test]
    async fn test_no_result_gate_logs_no_warning() {
        read_checked(MiddlewareSet::new()).await;
    }
}

mod test_chat_agent_multiple_middleware_ordering {
    use super::*;

    #[tokio::test]
    async fn test_multiple_agent_middleware_execution_order() {
        let log = Log::default();
        let client = FakeClient::default();
        let middleware = ["first", "second", "third"]
            .into_iter()
            .fold(MiddlewareSet::new(), |set, name| {
                set.with_agent(trace(name, &log))
            });
        in_time(agent(&client, middleware).run("test message"))
            .await
            .unwrap();
        assert_eq!(client.calls(), 1);
        assert_eq!(log.take(), nested(&["first", "second", "third"]));
    }

    async fn mixed(tools: &[&'static str]) {
        let log = Log::default();
        let client = FakeClient::default();
        let mut middleware = MiddlewareSet::new()
            .with_agent(trace("class_agent", &log))
            .with_agent(trace("function_agent", &log));
        for name in tools {
            middleware = middleware.with_tool(trace(name, &log));
        }
        let agent = agent(&client, middleware);
        in_time(agent.run("test message")).await.unwrap();
        assert_eq!(client.calls(), 1);
        assert_eq!(log.take(), nested(&["class_agent", "function_agent"]));
    }

    #[tokio::test]
    async fn test_mixed_middleware_types_with_chat_agent() {
        mixed(&["class_function", "function_function"]).await;
    }

    #[tokio::test]
    async fn test_mixed_middleware_types_with_supported_client() {
        mixed(&["function_function"]).await;
    }
}
