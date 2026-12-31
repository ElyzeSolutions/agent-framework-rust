mod test_purview_exceptions {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_purview::PurviewFailure;

    fn check(failure: PurviewFailure, text: &str, kind: ErrorKind) {
        let error = failure.error(text);
        assert_eq!(error.to_string(), text);
        assert_eq!(error.kind(), kind);
        assert_eq!(PurviewFailure::of(&error), Some(failure));
    }

    #[test]
    fn test_purview_service_error() {
        let kind = ErrorKind::IntegrationInvalidResponse;
        check(PurviewFailure::Service, "Service error occurred", kind);
    }

    #[test]
    fn test_purview_authentication_error() {
        let kind = ErrorKind::IntegrationInvalidAuth;
        check(
            PurviewFailure::Authentication,
            "Authentication failed",
            kind,
        );
    }

    #[test]
    fn test_purview_payment_required_error() {
        let kind = ErrorKind::Integration;
        check(PurviewFailure::PaymentRequired, "Payment required", kind);
    }

    #[test]
    fn test_purview_rate_limit_error() {
        let kind = ErrorKind::Integration;
        check(PurviewFailure::RateLimit, "Rate limit exceeded", kind);
    }

    #[test]
    fn test_purview_request_error() {
        check(
            PurviewFailure::Request,
            "Request failed",
            ErrorKind::Integration,
        );
    }
}
