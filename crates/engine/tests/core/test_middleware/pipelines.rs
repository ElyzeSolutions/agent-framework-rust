//! A chain without middleware, with one, and with one that stops it.

use super::*;

async fn no_middleware<C: Place>() {
    let end = says(&Log::default(), "response");
    let response = whole::<C>(Vec::new(), &end).await;
    assert_eq!(response, Some(C::answer("response")));
}

async fn with_middleware<C: Place>() {
    let log = Log::default();
    let response = whole::<C>(vec![logs(&log, "test")], &says(&log, "response")).await;
    assert_eq!(response, Some(C::answer("response")));
    assert_eq!(log.lines(), ["test_before", "handler", "test_after"]);
}

async fn stream_no_middleware<C: Place>() {
    let read = read::<C>(Vec::new(), &streams(&Log::default())).await;
    assert_eq!(read.unwrap().0, ["chunk1", "chunk2"]);
}

/// The code after `next` runs when the stream is open. Nobody has read it then.
async fn stream_with_middleware<C: Place>() {
    let log = Log::default();
    let read = read::<C>(vec![logs(&log, "test")], &streams(&log)).await;
    assert_eq!(read.unwrap().0, ["chunk1", "chunk2"]);
    let expected = ["test_before", "test_after", "handler_start", "handler_end"];
    assert_eq!(log.lines(), expected);
}

async fn stopped_before<C: Place>() {
    let log = Log::default();
    let response = whole::<C>(vec![stops(false)], &says(&log, "response")).await;
    assert_eq!((response, log.lines().len()), (None, 0));
}

async fn stopped_after<C: Place>() {
    let log = Log::default();
    let response = whole::<C>(vec![stops(true)], &says(&log, "response")).await;
    assert_eq!(response, Some(C::answer("response")));
    assert_eq!(log.lines(), ["handler"]);
}

async fn stream_stopped_before<C: Place>() {
    let log = Log::default();
    assert!(
        read::<C>(vec![stops(false)], &streams(&log))
            .await
            .is_none()
    );
    assert_eq!(log.lines(), [""; 0]);
}

async fn stream_stopped_after<C: Place>() {
    let log = Log::default();
    let read = read::<C>(vec![stops(true)], &streams(&log)).await;
    assert_eq!(read.unwrap().0, ["chunk1", "chunk2"]);
    assert_eq!(log.lines(), ["handler_start", "handler_end"]);
}

mod test_agent_middleware_pipeline {
    use agent_framework_core::{AgentContext, MiddlewareSet, Session, from_fn};

    use super::*;

    #[test]
    fn test_init_empty() {
        assert!(MiddlewareSet::new().is_empty());
    }

    #[test]
    fn test_init_with_class_middleware() {
        assert_eq!(sizes(&MiddlewareSet::new().with_agent(Pass)), [1, 0, 0]);
    }

    #[test]
    fn test_init_with_function_middleware() {
        let middleware = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move { next.run(context).await })
        });
        let set = MiddlewareSet::new().with_agent(middleware);
        assert_eq!(sizes(&set), [1, 0, 0]);
    }

    #[tokio::test]
    async fn test_execute_no_middleware() {
        no_middleware::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_with_middleware() {
        with_middleware::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_no_middleware() {
        stream_no_middleware::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_with_middleware() {
        stream_with_middleware::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_with_pre_next_termination() {
        stopped_before::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_with_post_next_termination() {
        stopped_after::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_with_pre_next_termination() {
        stream_stopped_before::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_with_post_next_termination() {
        stream_stopped_after::<AgentContext>().await;
    }

    /// Runs with this session. Gives the session that the middleware saw.
    async fn seen(session: Option<Session>) -> Option<Session> {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Some(Session::new())));
        let captured = std::sync::Arc::clone(&seen);
        let capture = from_fn(move |context: &mut AgentContext, next| {
            captured
                .lock()
                .unwrap()
                .clone_from(&context.request.session);
            Box::pin(async move { next.run(context).await })
        });
        let mut context = <AgentContext as Place>::new("test");
        context.request.session = session;
        let end = says(&Log::default(), "response");
        let response = whole_of(set_with(capture), &end, &mut context).await;
        assert_eq!(response, Some(AgentContext::answer("response")));
        seen.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn test_execute_with_session_in_context() {
        let session = Session::new();
        assert_eq!(seen(Some(session.clone())).await, Some(session));
    }

    #[tokio::test]
    async fn test_execute_with_no_session_in_context() {
        assert_eq!(seen(None).await, None);
    }
}

mod test_function_middleware_pipeline {
    use std::sync::Arc;

    use agent_framework_core::{MiddlewareSet, ToolCall, ToolError, from_fn};

    use super::*;

    fn ends(is_after: bool) -> Chain<ToolCall> {
        vec![Arc::new(from_fn(move |call: &mut ToolCall, next| {
            Box::pin(async move {
                if is_after {
                    next.run(call).await?;
                }
                Err(ToolError::EndRun(None))
            })
        }))]
    }

    /// The loop must hear of the end, so the chain does not swallow it.
    #[tokio::test]
    async fn test_execute_with_pre_next_termination() {
        let log = Log::default();
        let mut call = tool_call("test");
        let end = around(ends(false), &gives(&log, "test result"), &mut call).await;
        assert!(matches!(end, Err(ToolError::EndRun(None))));
        assert_eq!(log.lines(), [""; 0]);
    }

    #[tokio::test]
    async fn test_execute_with_post_next_termination() {
        let log = Log::default();
        let mut call = tool_call("test");
        let end = around(ends(true), &gives(&log, "test result"), &mut call).await;
        assert!(matches!(end, Err(ToolError::EndRun(None))));
        assert_eq!(log.lines(), ["handler"]);
        assert_eq!(output(&call).unwrap(), "test result");
    }

    #[tokio::test]
    async fn test_failed_final_handler_publishes_no_result() {
        let swallow = from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move {
                assert!(next.run(call).await.is_err());
                assert!(call.output.is_none());
                Ok(())
            })
        });
        let end = Gives {
            log: Log::default(),
            text: None,
        };
        let mut call = tool_call("test");
        around(vec![Arc::new(swallow)], &end, &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call), None);
        assert_eq!(end.log.lines(), ["handler"]);
    }

    #[test]
    fn test_init_empty() {
        assert!(MiddlewareSet::new().is_empty());
    }

    #[test]
    fn test_init_with_class_middleware() {
        assert_eq!(sizes(&MiddlewareSet::new().with_tool(Pass)), [0, 0, 1]);
    }

    #[test]
    fn test_init_with_function_middleware() {
        let middleware =
            from_fn(|call: &mut ToolCall, next| Box::pin(async move { next.run(call).await }));
        let set = MiddlewareSet::new().with_tool(middleware);
        assert_eq!(sizes(&set), [0, 0, 1]);
    }

    #[tokio::test]
    async fn test_execute_no_middleware() {
        let mut call = tool_call("test");
        let end = gives(&Log::default(), "function_result");
        around(Vec::new(), &end, &mut call).await.unwrap();
        assert_eq!(output(&call).unwrap(), "function_result");
    }

    #[tokio::test]
    async fn test_execute_with_middleware() {
        let log = Log::default();
        let chain: Chain<ToolCall> = vec![Arc::new(Logs {
            log: log.clone(),
            name: "test",
        })];
        let mut call = tool_call("test");
        around(chain, &gives(&log, "function_result"), &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call).unwrap(), "function_result");
        assert_eq!(log.lines(), ["test_before", "handler", "test_after"]);
    }
}

mod test_chat_middleware_pipeline {
    use std::sync::Arc;

    use agent_framework_core::{ChatContext, Middleware, MiddlewareSet, from_fn};

    use super::*;

    #[test]
    fn test_init_empty() {
        assert!(MiddlewareSet::new().is_empty());
    }

    #[test]
    fn test_init_with_class_middleware() {
        assert_eq!(sizes(&MiddlewareSet::new().with_chat(Pass)), [0, 1, 0]);
    }

    #[test]
    fn test_init_with_function_middleware() {
        let middleware = from_fn(|context: &mut ChatContext, next| {
            Box::pin(async move { next.run(context).await })
        });
        let set = MiddlewareSet::new().with_chat(middleware);
        assert_eq!(sizes(&set), [0, 1, 0]);
    }

    #[tokio::test]
    async fn test_execute_no_middleware() {
        no_middleware::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_execute_with_middleware() {
        with_middleware::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_no_middleware() {
        stream_no_middleware::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_with_middleware() {
        stream_with_middleware::<ChatContext>().await;
    }

    /// The change of an inner middleware comes before the change of an outer one.
    #[tokio::test]
    async fn test_stream_result_transforms_follow_middleware_unwind_order() {
        fn adds(suffix: &'static str) -> Arc<dyn Middleware<ChatContext>> {
            Arc::new(from_fn(move |context: &mut ChatContext, next| {
                Box::pin(async move {
                    next.run(context).await?;
                    context.change_reply(|reply| {
                        reply.map_response(move |response| {
                            Ok(ChatContext::answer(&(response.text() + suffix)))
                        })
                    });
                    Ok(())
                })
            }))
        }
        let end = says(&Log::default(), "base");
        let response = whole(vec![adds("-outer"), adds("-inner")], &end).await;
        assert_eq!(response.unwrap().text(), "base-inner-outer");
    }

    #[tokio::test]
    async fn test_execute_with_pre_next_termination() {
        stopped_before::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_execute_with_post_next_termination() {
        stopped_after::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_with_pre_next_termination() {
        stream_stopped_before::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_execute_stream_with_post_next_termination() {
        stream_stopped_after::<ChatContext>().await;
    }
}
