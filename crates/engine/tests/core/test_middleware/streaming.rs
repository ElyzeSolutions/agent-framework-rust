//! Middleware knows how the answer goes out, and a stream stays live through it.

use std::sync::Arc;

use agent_framework_core::{Delivery, Next, from_fn};

use super::*;

async fn flags<C: Place>() {
    let log = Log::default();
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let writer = |name: &'static str| -> Arc<dyn Middleware<C>> {
            let log = log.clone();
            Arc::new(from_fn(move |context: &mut C, next: Next<'_, C>| {
                log.add(format!("{name} {:?}", context.delivery()));
                Box::pin(async move { next.run(context).await })
            }))
        };
        let mut context = C::new("test");
        *context.delivery() = delivery;
        let end = says(&Log::default(), "response");
        let chain = vec![writer("outer"), writer("inner")];
        agent_framework_engine::run_middleware(&chain, &end, &mut context)
            .await
            .unwrap();
    }
    let expected = [
        "outer Whole",
        "inner Whole",
        "outer Streamed",
        "inner Streamed",
    ];
    assert_eq!(log.lines(), expected);
}

async fn stays_live<C: Place>() {
    let log = Log::default();
    let end = streams(&log);
    let mut context = C::new("test");
    let chain = vec![logs::<C>(&log, "stream")];
    let mut stream = agent_framework_engine::run_middleware(&chain, &end, &mut context)
        .await
        .unwrap()
        .unwrap();
    while let Some(update) = futures_util::StreamExt::next(&mut stream).await {
        log.add(format!("read {}", C::update_text(&update.unwrap())));
    }
    let expected = [
        "stream_before",
        "stream_after",
        "handler_start",
        "read chunk1",
        "read chunk2",
        "handler_end",
    ];
    assert_eq!(log.lines(), expected);
}

mod test_streaming_scenarios {
    use agent_framework_core::{AgentContext, ChatContext};

    use super::*;

    #[tokio::test]
    async fn test_streaming_flag_validation() {
        flags::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_streaming_middleware_behavior() {
        stays_live::<AgentContext>().await;
    }

    #[tokio::test]
    async fn test_chat_streaming_flag_validation() {
        flags::<ChatContext>().await;
    }

    #[tokio::test]
    async fn test_chat_streaming_middleware_behavior() {
        stays_live::<ChatContext>().await;
    }
}
