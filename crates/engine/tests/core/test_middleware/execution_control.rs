//! A middleware that does not call `next`: nothing after it runs.

use std::sync::Arc;

use agent_framework_core::{Next, Stage, from_fn};

use super::*;

fn no_next<C: Stage + 'static>(log: &Log) -> Arc<dyn Middleware<C>> {
    let log = log.clone();
    Arc::new(from_fn(move |_: &mut C, _: Next<'_, C>| {
        log.add("first");
        Box::pin(std::future::ready(Ok(())))
    }))
}

async fn nothing_runs<C: Place>(is_streamed: bool) {
    let log = Log::default();
    let chain = vec![no_next::<C>(&log)];
    let response = if is_streamed {
        read(chain, &streams(&log)).await.map(|read| read.1)
    } else {
        whole(chain, &says(&log, "should not execute")).await
    };
    assert_eq!(response, None);
    assert_eq!(log.lines(), ["first"]);
}

async fn the_second_one_does_not_run<C: Place>() {
    let log = Log::default();
    let chain = vec![no_next::<C>(&log), logs(&log, "second")];
    let response = whole(chain, &says(&log, "should not execute")).await;
    assert_eq!(response, None);
    assert_eq!(log.lines(), ["first"]);
}

mod test_middleware_execution_control {
    use agent_framework_core::{AgentContext, ChatContext};

    use super::*;

    #[tokio::test]
    async fn test_agent_middleware_no_next_no_execution() {
        nothing_runs::<AgentContext>(false).await;
    }

    #[tokio::test]
    async fn test_agent_middleware_no_next_no_streaming_execution() {
        nothing_runs::<AgentContext>(true).await;
    }

    #[tokio::test]
    async fn test_function_middleware_no_next_no_execution() {
        let log = Log::default();
        let mut call = tool_call("test");
        let end = gives(&log, "should not execute");
        around(vec![no_next(&log)], &end, &mut call).await.unwrap();
        assert_eq!(output(&call), None);
        assert_eq!(log.lines(), ["first"]);
    }

    #[tokio::test]
    async fn test_multiple_middlewares_early_stop() {
        the_second_one_does_not_run::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_chat_middleware_no_next_no_execution() {
        nothing_runs::<ChatContext>(false).await;
    }

    #[tokio::test]
    async fn test_chat_middleware_no_next_no_streaming_execution() {
        nothing_runs::<ChatContext>(true).await;
    }

    #[tokio::test]
    async fn test_multiple_chat_middlewares_early_stop() {
        the_second_one_does_not_run::<ChatContext>().await;
    }
}
