mod test_purview_policy_middleware {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use agent_framework_core::AgentStream;
    use agent_framework_core::types::{
        AgentResponse, AgentResponseUpdate, ContinuationToken, Message,
    };
    use agent_framework_purview::model::Activity;
    use agent_framework_testkit::in_time;
    use futures_util::FutureExt as _;
    use serde_json::json;

    use super::super::{ends_with, guard, hello, run, updates};
    use crate::support::play::Checks;

    /// Sets the flag when it is dropped.
    struct Closed(Arc<AtomicBool>);

    impl Drop for Closed {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn test_middleware_streaming_response_is_evaluated_and_blocked() {
        let checks = Checks::blocks_answer(true);
        let passed = run(guard(&checks), hello(), updates(&["confidential"])).await;
        assert_eq!(passed.text().await, "Response blocked by policy");
        let asked = checks.asked();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1].activity, Activity::DOWNLOAD_TEXT);
        assert_eq!(asked[1].text, "confidential");
    }

    #[tokio::test]
    async fn test_middleware_streaming_response_passes_when_allowed() {
        let checks = Checks::blocks_answer(false);
        let passed = run(guard(&checks), hello(), updates(&["all ", "clear"])).await;
        assert_eq!(passed.text().await, "all clear");
        let asked = checks.asked();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1].user_id.as_deref(), Some("user-123"));
    }

    #[tokio::test]
    async fn test_middleware_streaming_releases_the_evaluated_content_not_the_buffered_updates() {
        let checks = Checks::blocks_answer(false);
        let answer = AgentResponse::new(vec![Message::assistant("benign")]);
        let passed = run(guard(&checks), hello(), ends_with("confidential", answer)).await;
        assert_eq!(passed.text().await, "benign");
    }

    #[tokio::test]
    async fn test_middleware_streaming_preserves_response_level_metadata() {
        let token = json!({"token": "token-1"}).as_object().cloned().unwrap();
        let answer = AgentResponse {
            response_id: Some("resp-1".to_owned()),
            agent_id: Some("agent-1".to_owned()),
            continuation_token: Some(ContinuationToken(token.clone())),
            additional_properties: json!({"custom": "value"}).as_object().cloned().unwrap(),
            ..AgentResponse::new(vec![Message::assistant("all clear")])
        };
        let checks = Checks::blocks_answer(false);
        let passed = run(guard(&checks), hello(), ends_with("all clear", answer)).await;
        let (updates, _) = passed.read().await;
        let last = updates.last().unwrap();
        assert_eq!(last.response_id.as_deref(), Some("resp-1"));
        assert_eq!(last.agent_id.as_deref(), Some("agent-1"));
        assert_eq!(last.continuation_token, Some(ContinuationToken(token)));
        assert_eq!(
            last.additional_properties.as_ref().unwrap()["custom"],
            "value"
        );
    }

    #[tokio::test]
    async fn test_middleware_streaming_closes_the_inner_stream_when_never_pulled() {
        let closed = Arc::new(AtomicBool::new(false));
        let guard_of_stream = Closed(Arc::clone(&closed));
        let stream = AgentStream::generate(|_| async move {
            let _guard = guard_of_stream;
            Ok(AgentResponse::default())
        });
        let checks = Checks::blocks_answer(false);
        let mut passed = run(guard(&checks), hello(), stream).await;
        let mut stream = passed.context.reply.take().unwrap();
        assert!(!closed.load(Ordering::SeqCst));
        in_time(stream.close()).await.unwrap();
        drop(stream);
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(checks.asked().len(), 1);
    }

    #[tokio::test]
    async fn test_middleware_streaming_closes_the_inner_stream_when_the_drain_is_cancelled() {
        let closed = Arc::new(AtomicBool::new(false));
        let guard_of_stream = Closed(Arc::clone(&closed));
        let stream = AgentStream::generate(|out| async move {
            let _guard = guard_of_stream;
            out.send(AgentResponseUpdate::text_part("partial")).await;
            std::future::pending().await
        });
        let checks = Checks::blocks_answer(false);
        let mut passed = run(guard(&checks), hello(), stream).await;
        let mut stream = passed.context.reply.take().unwrap();
        // The reader waits for the first update, and the check still waits for the end.
        assert!(
            futures_util::StreamExt::next(&mut stream)
                .now_or_never()
                .is_none()
        );
        assert!(!closed.load(Ordering::SeqCst));
        drop(stream);
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(checks.asked().len(), 1);
    }
}
