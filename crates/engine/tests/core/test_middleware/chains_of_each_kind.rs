//! Objects, functions and both together, in their order, and what they see.

use std::sync::Arc;

use agent_framework_core::{Next, from_fn};

use super::*;

/// Writes into the shared data of the context before and after the rest.
macro_rules! marks {
    ($context:ty, $log:expr) => {{
        let log = $log.clone();
        from_fn(move |context: &mut $context, next: Next<'_, $context>| {
            let log = log.clone();
            Box::pin(async move {
                let data = context.metadata.all_json_mut();
                data.insert("before".to_owned(), true.into());
                log.add("before");
                next.run(context).await?;
                let data = context.metadata.all_json_mut();
                data.insert("after".to_owned(), true.into());
                log.add("after");
                Ok(())
            })
        })
    }};
}

/// An object, and then a function.
fn mixed<C: Place>(log: &Log) -> Chain<C> {
    let class = Logs {
        log: log.clone(),
        name: "class",
    };
    vec![Arc::new(class), logs(log, "function")]
}

async fn run_mixed<C: Place>() {
    let log = Log::default();
    assert!(
        whole::<C>(mixed(&log), &says(&log, "response"))
            .await
            .is_some()
    );
    let expected = [
        "class_before",
        "function_before",
        "handler",
        "function_after",
        "class_after",
    ];
    assert_eq!(log.lines(), expected);
}

async fn run_three<C: Place>() {
    let log = Log::default();
    let chain = vec![
        logs::<C>(&log, "first"),
        logs(&log, "second"),
        logs(&log, "third"),
    ];
    assert!(whole(chain, &says(&log, "response")).await.is_some());
    let expected = [
        "first_before",
        "second_before",
        "third_before",
        "handler",
        "third_after",
        "second_after",
        "first_after",
    ];
    assert_eq!(log.lines(), expected);
}

fn tool_log(log: &Log, name: &'static str) -> Arc<dyn Middleware<agent_framework_core::ToolCall>> {
    let log = log.clone();
    Arc::new(Logs { log, name })
}

mod test_class_based_middleware {
    use agent_framework_core::{AgentContext, ToolCall};
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn test_agent_middleware_execution() {
        let log = Log::default();
        let mut context = <AgentContext as Place>::new("test");
        let chain = set_with(marks!(AgentContext, log));
        let response = whole_of(chain, &says(&log, "response"), &mut context).await;
        assert!(response.is_some());
        let data = json!(context.metadata.all_json());
        assert_eq!(data, json!({"before": true, "after": true}));
        assert_eq!(log.lines(), ["before", "handler", "after"]);
    }

    #[tokio::test]
    async fn test_function_middleware_execution() {
        let log = Log::default();
        let mut call = tool_call("test");
        let chain: Chain<ToolCall> = vec![Arc::new(marks!(ToolCall, log))];
        around(chain, &gives(&log, "result"), &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call).unwrap(), "result");
        let data = json!(call.metadata.all_json());
        assert_eq!(data, json!({"before": true, "after": true}));
        assert_eq!(log.lines(), ["before", "handler", "after"]);
    }
}

mod test_function_based_middleware {
    use agent_framework_core::{AgentContext, ToolCall};

    use super::*;

    #[tokio::test]
    async fn test_agent_function_middleware() {
        let log = Log::default();
        let chain = vec![logs::<AgentContext>(&log, "function")];
        assert!(whole(chain, &says(&log, "response")).await.is_some());
        let expected = ["function_before", "handler", "function_after"];
        assert_eq!(log.lines(), expected);
    }

    #[tokio::test]
    async fn test_function_function_middleware() {
        let log = Log::default();
        let chain: Chain<ToolCall> = vec![Arc::new(marks!(ToolCall, log))];
        let mut call = tool_call("test");
        around(chain, &gives(&log, "result"), &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call).unwrap(), "result");
        assert_eq!(call.metadata.json("before").unwrap(), true);
        assert_eq!(log.lines(), ["before", "handler", "after"]);
    }
}

mod test_mixed_middleware {
    use agent_framework_core::{AgentContext, ChatContext, ToolCall};

    use super::*;

    #[tokio::test]
    async fn test_mixed_agent_middleware() {
        run_mixed::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_mixed_function_middleware() {
        let log = Log::default();
        let chain: Chain<ToolCall> = vec![tool_log(&log, "class"), Arc::new(marks!(ToolCall, log))];
        let mut call = tool_call("test");
        around(chain, &gives(&log, "result"), &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call).unwrap(), "result");
        let expected = ["class_before", "before", "handler", "after", "class_after"];
        assert_eq!(log.lines(), expected);
    }

    #[tokio::test]
    async fn test_mixed_chat_middleware() {
        run_mixed::<ChatContext>().await;
    }
}

mod test_multiple_middleware_ordering {
    use agent_framework_core::{AgentContext, ChatContext};

    use super::*;

    #[tokio::test]
    async fn test_agent_middleware_execution_order() {
        run_three::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_function_middleware_execution_order() {
        let log = Log::default();
        let chain = vec![tool_log(&log, "first"), tool_log(&log, "second")];
        let mut call = tool_call("test");
        around(chain, &gives(&log, "result"), &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call).unwrap(), "result");
        let expected = [
            "first_before",
            "second_before",
            "handler",
            "second_after",
            "first_after",
        ];
        assert_eq!(log.lines(), expected);
    }

    #[tokio::test]
    async fn test_chat_middleware_execution_order() {
        run_three::<ChatContext>().await;
    }
}

mod test_context_content_validation {
    use agent_framework_core::types::Message;
    use agent_framework_core::{AgentContext, ChatContext, Delivery, ToolCall};
    use serde_json::json;

    use super::*;

    /// The last middleware sees what the first one wrote.
    macro_rules! is_validated {
        ($context:ty) => {
            from_fn(|context: &mut $context, next: Next<'_, $context>| {
                assert_eq!(context.metadata.json("validated").unwrap(), true);
                Box::pin(async move { next.run(context).await })
            })
        };
    }

    macro_rules! validates {
        ($context:ty, $check:expr) => {
            from_fn(|context: &mut $context, next: Next<'_, $context>| {
                let check: fn(&$context) = $check;
                check(context);
                let data = context.metadata.all_json_mut();
                data.insert("validated".to_owned(), true.into());
                Box::pin(async move { next.run(context).await })
            })
        };
    }

    #[tokio::test]
    async fn test_agent_context_validation() {
        let check = validates!(AgentContext, |context| {
            assert_eq!(context.agent, agent());
            assert_eq!(context.request.input, [Message::user("test")]);
            assert_eq!(context.request.delivery, Delivery::Whole);
        });
        let chain: Chain<AgentContext> =
            vec![Arc::new(check), Arc::new(is_validated!(AgentContext))];
        let end = says(&Log::default(), "response");
        assert!(whole(chain, &end).await.is_some());
    }

    #[tokio::test]
    async fn test_function_context_validation() {
        let check = validates!(ToolCall, |call| {
            assert_eq!(call.tool().name(), "test_function");
            assert_eq!(json!(call.arguments), json!({"name": "test"}));
        });
        let chain: Chain<ToolCall> = vec![Arc::new(check), Arc::new(is_validated!(ToolCall))];
        let mut call = tool_call("test");
        around(chain, &gives(&Log::default(), "result"), &mut call)
            .await
            .unwrap();
        assert_eq!(output(&call).unwrap(), "result");
    }

    #[tokio::test]
    async fn test_chat_context_validation() {
        let check = validates!(ChatContext, |context| {
            let messages: Vec<&Message> = context.request.messages.visible().collect();
            assert_eq!(messages, [&Message::user("test")]);
            assert_eq!(context.request.delivery, Delivery::Whole);
            assert_eq!(context.request.options.temperature, Some(0.5));
            assert!(context.reply.is_none());
        });
        let chain: Chain<ChatContext> = vec![Arc::new(check), Arc::new(is_validated!(ChatContext))];
        let mut context = <ChatContext as Place>::new("test");
        context.request.options.temperature = Some(0.5);
        let end = says(&Log::default(), "response");
        assert!(whole_of(chain, &end, &mut context).await.is_some());
    }
}
