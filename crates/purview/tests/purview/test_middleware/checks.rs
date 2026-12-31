mod test_purview_policy_middleware {
    use agent_framework_core::Halt;
    use agent_framework_core::types::{Error, ErrorKind, Message, Role};
    use agent_framework_purview::model::Activity;
    use agent_framework_purview::{PurviewFailure, PurviewPolicyMiddleware};
    use agent_framework_testkit::{Logs, sensitive_values};

    use super::super::{context, guard, hello, run, say};
    use crate::support::play::{Checks, tolerant};

    fn unpaid() -> Error {
        PurviewFailure::PaymentRequired.error("Payment required")
    }

    fn broken(text: &str) -> Error {
        Error::new(ErrorKind::Other, text)
    }

    #[tokio::test]
    async fn test_middleware_allows_clean_prompt() {
        let checks = Checks::new([Ok(false)]);
        let input = context(vec![Message::user("Hello, how are you?")]);
        let passed = run(guard(&checks), input, say("I'm good, thanks!")).await;
        assert!(passed.is_called);
        assert!(passed.end.is_ok());
        assert_eq!(passed.answer().await.unwrap().text(), "I'm good, thanks!");
    }

    #[tokio::test]
    async fn test_middleware_blocks_prompt_on_policy_violation() {
        let checks = Checks::new([Ok(true)]);
        let input = context(vec![Message::user("Sensitive information")]);
        let passed = run(guard(&checks), input, say("no")).await;
        assert!(!passed.is_called);
        assert!(matches!(passed.end, Err(Halt::Stop)));
        let answer = passed.answer().await.unwrap();
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].role, Role::SYSTEM);
        assert_eq!(answer.text(), "Prompt blocked by policy");
    }

    #[tokio::test]
    async fn test_middleware_checks_response() {
        let checks = Checks::blocks_answer(true);
        let passed = run(guard(&checks), hello(), say("Some sensitive information")).await;
        let answer = passed.answer().await.unwrap();
        assert_eq!(checks.asked().len(), 2);
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].role, Role::SYSTEM);
        assert_eq!(answer.text(), "Response blocked by policy");
    }

    #[tokio::test]
    async fn test_middleware_processor_receives_correct_activity() {
        let checks = Checks::new([Ok(false)]);
        let passed = run(guard(&checks), hello(), say("Response")).await;
        passed.answer().await.unwrap();
        let asked = checks.asked();
        let activities: Vec<_> = asked.iter().map(|it| it.activity.clone()).collect();
        assert_eq!(activities, [Activity::UPLOAD_TEXT, Activity::DOWNLOAD_TEXT]);
        assert_eq!(asked[1].text, "Response");
    }

    #[tokio::test]
    async fn test_middleware_payment_required_in_pre_check_raises_by_default() {
        let checks = Checks::new([Err(unpaid())]);
        let passed = run(guard(&checks), hello(), say("no")).await;
        assert!(!passed.is_called);
        let Err(Halt::Fail(error)) = passed.end else {
            panic!("the run must fail");
        };
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
    }

    #[tokio::test]
    async fn test_middleware_payment_required_in_post_check_raises_by_default() {
        let checks = Checks::fails_at_answer(unpaid());
        let passed = run(guard(&checks), hello(), say("OK")).await;
        let error = passed.answer().await.unwrap_err();
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
    }

    #[tokio::test]
    async fn test_middleware_post_check_exception_raises_when_ignore_exceptions_false() {
        let checks = Checks::fails_at_answer(broken("Post-check blew up"));
        let passed = run(guard(&checks), hello(), say("OK")).await;
        let error = passed.answer().await.unwrap_err();
        assert_eq!(error.message(), "Post-check blew up");
    }

    #[tokio::test]
    async fn test_middleware_handles_pre_check_exception() {
        let checks = Checks::new([Err(broken("Pre-check error"))]);
        let middleware = PurviewPolicyMiddleware::new(checks.clone(), tolerant());
        let passed = run(middleware, hello(), say("Response")).await;
        assert_eq!(passed.answer().await.unwrap().text(), "Response");
        assert_eq!(checks.asked().len(), 2);
    }

    #[tokio::test]
    async fn test_middleware_handles_post_check_exception() {
        let checks = Checks::fails_at_answer(broken("Post-check error"));
        let middleware = PurviewPolicyMiddleware::new(checks.clone(), tolerant());
        let passed = run(middleware, hello(), say("Response")).await;
        assert_eq!(passed.answer().await.unwrap().text(), "Response");
        assert_eq!(checks.asked().len(), 2);
    }

    #[tokio::test]
    async fn test_middleware_with_ignore_exceptions_true() {
        let logs = Logs::start();
        let checks = Checks::new([Err(broken("Test error"))]);
        let middleware = PurviewPolicyMiddleware::new(checks, tolerant());
        let mut hello = hello();
        hello.request.values = sensitive_values();
        let passed = run(middleware, hello, say("Response")).await;
        assert!(passed.is_called);
        assert!(passed.end.is_ok());
        assert_eq!(passed.answer().await.unwrap().text(), "Response");
        let lines = logs.lines();
        assert!(lines.iter().any(|(_, line)| line.contains("Test error")));
    }

    #[tokio::test]
    async fn test_middleware_with_ignore_exceptions_false() {
        let checks = Checks::new([Err(broken("Test error"))]);
        let passed = run(guard(&checks), hello(), say("no")).await;
        let Err(Halt::Fail(error)) = passed.end else {
            panic!("the run must fail");
        };
        assert_eq!(error.message(), "Test error");
        assert!(!passed.is_called);
    }
}
