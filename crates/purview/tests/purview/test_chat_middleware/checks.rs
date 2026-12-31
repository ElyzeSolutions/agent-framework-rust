mod test_purview_chat_policy_middleware {
    use agent_framework_core::Halt;
    use agent_framework_core::types::{Error, ErrorKind, Role};
    use agent_framework_purview::{PurviewChatPolicyMiddleware, PurviewFailure, PurviewSettings};

    use super::super::{call, guard, hello, say};
    use crate::support::play::{Checks, tolerant};

    fn unpaid() -> Error {
        PurviewFailure::PaymentRequired.error("Payment required")
    }

    fn broken(text: &str) -> Error {
        Error::new(ErrorKind::Other, text)
    }

    #[tokio::test]
    async fn test_allows_clean_prompt() {
        let checks = Checks::new([Ok(false)]);
        let passed = call(guard(&checks), hello(), say("Hi there")).await;
        assert!(passed.is_called);
        let answer = passed.answer().await.unwrap();
        assert_eq!(checks.asked().len(), 2);
        assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    }

    #[tokio::test]
    async fn test_blocks_prompt() {
        let checks = Checks::new([Ok(true)]);
        let passed = call(guard(&checks), hello(), say("no")).await;
        assert!(!passed.is_called);
        assert!(matches!(passed.end, Err(Halt::Stop)));
        let answer = passed.answer().await.unwrap();
        assert_eq!(answer.messages[0].role, Role::SYSTEM);
        assert_eq!(answer.text(), "Prompt blocked by policy");
    }

    #[tokio::test]
    async fn test_blocks_response() {
        let checks = Checks::blocks_answer(true);
        let passed = call(guard(&checks), hello(), say("Sensitive output")).await;
        let answer = passed.answer().await.unwrap();
        assert_eq!(checks.asked().len(), 2);
        assert_eq!(answer.messages[0].role, Role::SYSTEM);
        assert_eq!(answer.text(), "Response blocked by policy");
    }

    #[tokio::test]
    async fn test_chat_middleware_handles_post_check_exception() {
        let checks = Checks::fails_at_answer(broken("Post-check error"));
        let middleware = PurviewChatPolicyMiddleware::new(checks.clone(), tolerant());
        let passed = call(middleware, hello(), say("Response")).await;
        assert_eq!(passed.answer().await.unwrap().text(), "Response");
        assert_eq!(checks.asked().len(), 2);
    }

    #[tokio::test]
    async fn test_chat_middleware_uses_consistent_user_id() {
        let checks = Checks::new([Ok(false)]);
        let passed = call(guard(&checks), hello(), say("Response")).await;
        passed.answer().await.unwrap();
        let asked = checks.asked();
        let users: Vec<_> = asked.iter().map(|it| it.user_id.as_deref()).collect();
        assert_eq!(users, [None, Some("user-123")]);
    }

    #[tokio::test]
    async fn test_chat_middleware_handles_payment_required_pre_check() {
        let checks = Checks::new([Err(unpaid())]);
        let passed = call(guard(&checks), hello(), say("no")).await;
        assert!(!passed.is_called);
        let Err(Halt::Fail(error)) = passed.end else {
            panic!("the call must fail");
        };
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
    }

    #[tokio::test]
    async fn test_chat_middleware_handles_payment_required_post_check() {
        let checks = Checks::fails_at_answer(unpaid());
        let passed = call(guard(&checks), hello(), say("OK")).await;
        let error = passed.answer().await.unwrap_err();
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
    }

    #[tokio::test]
    async fn test_chat_middleware_ignores_payment_required_when_configured() {
        let mut settings = PurviewSettings::new("Test App");
        settings.ignore_payment_required = true;
        let checks = Checks::new([Err(unpaid())]);
        let middleware = PurviewChatPolicyMiddleware::new(checks, settings);
        let passed = call(middleware, hello(), say("Response")).await;
        assert_eq!(passed.answer().await.unwrap().text(), "Response");
    }

    #[tokio::test]
    async fn test_chat_middleware_with_ignore_exceptions() {
        let checks = Checks::new([Err(broken("Some error"))]);
        let middleware = PurviewChatPolicyMiddleware::new(checks, tolerant());
        let passed = call(middleware, hello(), say("Response")).await;
        assert_eq!(passed.answer().await.unwrap().text(), "Response");
    }

    #[tokio::test]
    async fn test_chat_middleware_raises_on_pre_check_exception_when_ignore_exceptions_false() {
        let checks = Checks::new([Err(broken("boom"))]);
        let passed = call(guard(&checks), hello(), say("no")).await;
        assert!(!passed.is_called);
        let Err(Halt::Fail(error)) = passed.end else {
            panic!("the call must fail");
        };
        assert_eq!(error.message(), "boom");
    }

    #[tokio::test]
    async fn test_chat_middleware_raises_on_post_check_exception_when_ignore_exceptions_false() {
        let checks = Checks::fails_at_answer(broken("post"));
        let passed = call(guard(&checks), hello(), say("OK")).await;
        assert_eq!(passed.answer().await.unwrap_err().message(), "post");
    }

    /// The ids of the conversation in both checks.
    async fn ids(conversation_id: Option<&str>) -> Vec<Option<String>> {
        let checks = Checks::new([Ok(false)]);
        let mut context = hello();
        context.request.options.conversation_id = conversation_id.map(Into::into);
        let passed = call(guard(&checks), context, say("Hi")).await;
        passed.answer().await.unwrap();
        checks.asked().into_iter().map(|it| it.session_id).collect()
    }

    #[tokio::test]
    async fn test_chat_middleware_uses_conversation_id_from_options() {
        let ids = ids(Some("conv-123")).await;
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0].as_deref(), Some("conv-123"));
    }

    #[tokio::test]
    async fn test_chat_middleware_passes_none_session_id_when_options_missing() {
        assert_eq!(ids(None).await, [None, None]);
    }

    #[tokio::test]
    async fn test_chat_middleware_session_id_used_in_post_check() {
        assert_eq!(ids(Some("conv-999")).await[1].as_deref(), Some("conv-999"));
    }
}
