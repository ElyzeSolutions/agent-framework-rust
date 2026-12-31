mod test_purview_chat_policy_middleware {
    use std::sync::Arc;

    use agent_framework_core::ChatStream;
    use agent_framework_core::types::{ChatResponse, ContinuationToken, Message};
    use agent_framework_purview::model::Activity;
    use agent_framework_testkit::in_time;
    use serde_json::json;

    use super::super::{call, ends_with, guard, hello, updates};
    use crate::support::play::Checks;

    #[tokio::test]
    async fn test_streaming_response_is_evaluated_and_blocked() {
        let checks = Checks::blocks_answer(true);
        let passed = call(guard(&checks), hello(), updates(&["confidential"])).await;
        assert_eq!(passed.text().await, "Response blocked by policy");
        let asked = checks.asked();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1].activity, Activity::DOWNLOAD_TEXT);
        assert_eq!(asked[1].text, "confidential");
    }

    #[tokio::test]
    async fn test_streaming_response_passes_when_allowed() {
        let checks = Checks::blocks_answer(false);
        let passed = call(guard(&checks), hello(), updates(&["all ", "clear"])).await;
        assert_eq!(passed.text().await, "all clear");
        let asked = checks.asked();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1].user_id.as_deref(), Some("user-123"));
    }

    #[tokio::test]
    async fn test_streaming_releases_the_evaluated_content_not_the_buffered_updates() {
        let checks = Checks::blocks_answer(false);
        let stream = ends_with("confidential", Message::assistant("benign").into());
        let passed = call(guard(&checks), hello(), stream).await;
        assert_eq!(passed.text().await, "benign");
    }

    #[tokio::test]
    async fn test_streaming_preserves_response_level_metadata() {
        let token = json!({"token": "token-1"}).as_object().cloned().unwrap();
        let answer = ChatResponse {
            response_id: Some("resp-1".to_owned()),
            conversation_id: Some("conv-1".to_owned()),
            model: Some("model-1".to_owned()),
            continuation_token: Some(ContinuationToken(token.clone())),
            additional_properties: json!({"custom": "value"}).as_object().cloned().unwrap(),
            ..ChatResponse::new(vec![Message::assistant("all clear")])
        };
        let checks = Checks::blocks_answer(false);
        let passed = call(guard(&checks), hello(), ends_with("all clear", answer)).await;
        let updates = passed.read().await;
        let last = updates.last().unwrap();
        assert_eq!(last.response_id.as_deref(), Some("resp-1"));
        assert_eq!(last.conversation_id.as_deref(), Some("conv-1"));
        assert_eq!(last.model.as_deref(), Some("model-1"));
        assert_eq!(last.continuation_token, Some(ContinuationToken(token)));
        assert_eq!(
            last.additional_properties.as_ref().unwrap()["custom"],
            "value"
        );
    }

    #[tokio::test]
    async fn test_streaming_closes_the_inner_stream_when_never_pulled() {
        let owned = Arc::new(());
        let inside = Arc::clone(&owned);
        let stream = ChatStream::generate(|_| async move {
            drop(inside);
            Ok(ChatResponse::default())
        });
        let checks = Checks::blocks_answer(false);
        let mut passed = call(guard(&checks), hello(), stream).await;
        let mut stream = passed.context.reply.take().unwrap();
        assert_eq!(Arc::strong_count(&owned), 2);
        in_time(stream.close()).await.unwrap();
        drop(stream);
        assert_eq!(Arc::strong_count(&owned), 1);
        assert_eq!(checks.asked().len(), 1);
    }
}
