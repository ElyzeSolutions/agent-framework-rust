mod test_incoming_request_error {
    use agent_framework_azurefunctions::RequestError;
    use agent_framework_core::types::{Error, ErrorKind};
    use http::StatusCode;

    #[test]
    fn test_incoming_request_error_default_status_code() {
        let error = RequestError::new("Invalid request");

        assert_eq!(error.to_string(), "Invalid request");
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn test_incoming_request_error_custom_status_code() {
        let error = RequestError::with_status("Unauthorized", StatusCode::UNAUTHORIZED);

        assert_eq!(error.to_string(), "Unauthorized");
        assert_eq!(error.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn test_incoming_request_error_is_value_error() {
        let error = Error::from(RequestError::new("Test error"));

        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn test_incoming_request_error_can_be_raised_and_caught() {
        fn refuse() -> Result<(), Box<dyn std::error::Error>> {
            Err(RequestError::new("Bad request"))?
        }

        let error = refuse().unwrap_err();
        let error = error.downcast_ref::<RequestError>().unwrap();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    }
}
