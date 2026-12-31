//! Middleware reads and replaces the reply of a run and of a model call, and the result of a tool.

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{Halt, Middleware, Next, ToolCall, from_fn};

use super::chains::*;

/// Answers without the rest of the chain, and stops it.
async fn stops_with_a_reply<C: Place>() {
    let log = Log::default();
    let stop = from_fn(|context: &mut C, _: Next<'_, C>| {
        context.set_reply(Stream::<C>::from_response(C::answer("terminated response")));
        Box::pin(std::future::ready(Err(Halt::Stop)))
    });
    let chain: Chain<C> = vec![logs(&log, "outer"), Arc::new(stop)];
    let response = whole(chain, &says(&log, "never")).await.unwrap();
    assert_eq!(C::text(&response), "terminated response");
    assert_eq!(log.lines(), ["outer_before"]);
}

/// The final answer comes from the updates as the source gave them. A change of the updates is not a change of the answer.
async fn changes_a_stream_and_stops<C: Place>() {
    let stop = from_fn(|context: &mut C, _: Next<'_, C>| {
        context.set_reply(live::<C>(&Log::default(), &["update"]));
        context.change(|reply| {
            let reply = reply.map_updates(|update| {
                C::update(&format!("{} transformed", C::update_text(&update)))
            });
            reply.map_response(|response| {
                Ok(C::answer(&format!("{} finalized", C::text(&response))))
            })
        });
        Box::pin(std::future::ready(Err(Halt::Stop)))
    });
    let end = streams(&Log::default());
    let (updates, response) = read::<C>(vec![Arc::new(stop)], &end).await.unwrap();
    assert_eq!(updates, ["update transformed"]);
    assert_eq!(C::text(&response), "update finalized");
    assert_eq!(end.log.lines(), [""; 0]);
}

/// Runs the rest and changes the result with `change`.
fn after(
    change: impl Fn(&str) -> Option<&'static str> + Copy + Send + Sync + 'static,
) -> Arc<dyn Middleware<ToolCall>> {
    Arc::new(from_fn(move |call: &mut ToolCall, next| {
        Box::pin(async move {
            assert_eq!(output(call), None);
            next.run(call).await?;
            if let Some(text) = change(&output(call).unwrap()) {
                call.output = Some(vec![Content::text(text)]);
            }
            Ok(())
        })
    }))
}

mod test_result_override_middleware {
    use agent_framework_core::{AgentContext, ChatContext};

    use super::*;

    #[tokio::test]
    async fn test_agent_middleware_termination_returns_exception_result() {
        stops_with_a_reply::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_agent_middleware_termination_applies_stream_hooks() {
        changes_a_stream_and_stops::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_chat_middleware_termination_returns_exception_result() {
        stops_with_a_reply::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_chat_middleware_termination_applies_stream_hooks() {
        changes_a_stream_and_stops::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_agent_middleware_response_override_non_streaming() {
        let log = Log::default();
        let change = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                let response = AgentContext::answer("overridden response");
                context.set_reply(Stream::<AgentContext>::from_response(response));
                Ok(())
            })
        });
        let chain: Chain<AgentContext> = vec![Arc::new(change)];
        let response = whole(chain, &says(&log, "original response")).await;
        assert_eq!(response.unwrap().text(), "overridden response");
        assert_eq!(log.lines(), ["handler"]);
    }

    #[tokio::test]
    async fn test_agent_middleware_response_override_streaming() {
        let change = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                let updates = &["overridden", " stream"];
                context.set_reply(live::<AgentContext>(&Log::default(), updates));
                Ok(())
            })
        });
        let end = streams(&Log::default());
        let read = read::<AgentContext>(vec![Arc::new(change)], &end).await;
        assert_eq!(read.unwrap().0, ["overridden", " stream"]);
        assert_eq!(end.log.lines(), [""; 0], "nobody read the first stream");
    }

    #[tokio::test]
    async fn test_function_middleware_result_override() {
        let log = Log::default();
        let mut call = tool_call("test");
        let chain = vec![after(|_| Some("overridden function result"))];
        let end = gives(&log, "original function result");
        around(chain, &end, &mut call).await.unwrap();
        assert_eq!(output(&call).unwrap(), "overridden function result");
        assert_eq!(log.lines(), ["handler"]);
    }

    #[tokio::test]
    async fn test_agent_middleware_conditional_no_next() {
        for (text, expected) in [
            ("Don't run this", None),
            ("Please execute this", Some("executed response")),
        ] {
            let only_execute = from_fn(|context: &mut AgentContext, next| {
                Box::pin(async move {
                    let mut input = context.request.input.iter();
                    if input.any(|message| message.text().contains("execute")) {
                        next.run(context).await?;
                    }
                    Ok(())
                })
            });
            let log = Log::default();
            let mut context = <AgentContext as Place>::new(text);
            let end = says(&log, "executed response");
            let response = whole_of(vec![Arc::new(only_execute)], &end, &mut context).await;
            assert_eq!(response, expected.map(AgentContext::answer));
            assert_eq!(log.lines().len(), usize::from(expected.is_some()));
        }
    }

    #[tokio::test]
    async fn test_function_middleware_conditional_no_next() {
        for (name, expected) in [
            ("test_no_action", None),
            ("test_execute", Some("executed function result")),
        ] {
            let only_execute = from_fn(|call: &mut ToolCall, next| {
                Box::pin(async move {
                    if call.arguments["name"].as_str().unwrap().contains("execute") {
                        next.run(call).await?;
                    }
                    Ok(())
                })
            });
            let log = Log::default();
            let mut call = tool_call(name);
            let end = gives(&log, "executed function result");
            around(vec![Arc::new(only_execute)], &end, &mut call)
                .await
                .unwrap();
            assert_eq!(output(&call).as_deref(), expected);
            assert_eq!(log.lines().len(), usize::from(expected.is_some()));
        }
    }
}

mod test_result_observability {
    use agent_framework_core::AgentContext;

    use super::*;

    /// Reads the answer after the rest of the chain. The caller still gets it.
    async fn observe(
        text: &'static str,
        change: fn(&str) -> Option<&'static str>,
    ) -> (Vec<String>, String) {
        let seen = Log::default();
        let log = seen.clone();
        let observer = from_fn(move |context: &mut AgentContext, next| {
            let log = log.clone();
            Box::pin(async move {
                assert!(context.reply.is_none());
                next.run(context).await?;
                let response = context.response().await?.unwrap();
                log.add(response.text());
                if let Some(text) = change(&response.text()) {
                    let response = AgentContext::answer(text);
                    context.set_reply(Stream::<AgentContext>::from_response(response));
                }
                Ok(())
            })
        });
        let end = says(&Log::default(), text);
        let chain: Chain<AgentContext> = vec![Arc::new(observer)];
        let response = whole(chain, &end).await.unwrap();
        (seen.lines(), response.text())
    }

    #[tokio::test]
    async fn test_agent_middleware_response_observability() {
        let (seen, response) = observe("executed response", |_| None).await;
        assert_eq!(seen, ["executed response"]);
        assert_eq!(response, "executed response");
    }

    #[tokio::test]
    async fn test_function_middleware_result_observability() {
        let mut call = tool_call("test");
        let see = after(|text| {
            assert_eq!(text, "executed function result");
            None
        });
        let end = gives(&Log::default(), "executed function result");
        around(vec![see], &end, &mut call).await.unwrap();
        assert_eq!(output(&call).unwrap(), "executed function result");
    }

    #[tokio::test]
    async fn test_agent_middleware_post_execution_override() {
        let change = |text: &str| {
            text.contains("modify")
                .then_some("modified after execution")
        };
        let (_, response) = observe("response to modify", change).await;
        assert_eq!(response, "modified after execution");
    }

    #[tokio::test]
    async fn test_function_middleware_post_execution_override() {
        let mut call = tool_call("test");
        let change = after(|text| {
            text.contains("modify")
                .then_some("modified after execution")
        });
        let end = gives(&Log::default(), "result to modify");
        around(vec![change], &end, &mut call).await.unwrap();
        assert_eq!(output(&call).unwrap(), "modified after execution");
    }
}
