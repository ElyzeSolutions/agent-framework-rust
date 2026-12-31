mod test_purview_client {
    use agent_framework_core::telemetry::FreshProcess;
    use agent_framework_core::types::{Error, ErrorKind};
    use agent_framework_purview::model::{
        ContentActivitiesRequest, PolicyLocation, ProcessContentRequest, ProtectionScopesRequest,
    };
    use agent_framework_purview::{PurviewClient, PurviewFailure, PurviewSettings, TokenInfo};
    use agent_framework_testkit::{FakeTransport, HttpReply, Logs};
    use http::StatusCode;
    use serde_json::json;

    use crate::support::{credential, person, status};
    use crate::test_purview_models::content;

    fn client(service: &FakeTransport) -> PurviewClient {
        client_with(service, &PurviewSettings::new("Test App"))
    }

    fn client_with(service: &FakeTransport, settings: &PurviewSettings) -> PurviewClient {
        PurviewClient::with_transport(service.clone(), credential(&person("test-user")), settings)
    }

    fn question() -> ProcessContentRequest {
        ProcessContentRequest::new(content("Test"), "user-123", "tenant-456")
    }

    fn scopes() -> ProtectionScopesRequest {
        let mut request = ProtectionScopesRequest::new("user-123", "tenant-456");
        request.locations = vec![PolicyLocation::new(PolicyLocation::APPLICATION, "app-id")];
        request.correlation_id = "corr-789".to_owned();
        request
    }

    fn no_payment() -> PurviewSettings {
        let mut settings = PurviewSettings::new("Test App");
        settings.ignore_payment_required = true;
        settings
    }

    fn header(service: &FakeTransport, name: &str) -> Option<String> {
        let value = service.sent()[0].headers.get(name).cloned()?;
        Some(value.to_str().unwrap().to_owned())
    }

    async fn failure(answer: HttpReply) -> Error {
        let service = FakeTransport::new().reply(answer);
        client(&service)
            .process_content(&question())
            .await
            .unwrap_err()
    }

    #[cfg(feature = "reqwest")]
    #[test]
    fn test_client_initialization() {
        let settings = PurviewSettings::new("Test App");
        let client = PurviewClient::new(credential(&person("test-user")), &settings).unwrap();
        let shown = format!("{client:?}");
        assert!(
            shown.contains("graph.microsoft.com") && shown.contains("10s"),
            "{shown}"
        );
    }

    #[tokio::test]
    async fn test_get_token_async_credential() {
        let service = FakeTransport::new().reply(HttpReply::json(&json!({})));
        client(&service).process_content(&question()).await.unwrap();
        let token = header(&service, "authorization").unwrap();
        assert_eq!(
            token,
            format!("Bearer {}", crate::support::token(&person("test-user")))
        );
    }

    #[tokio::test]
    async fn test_get_user_info_from_token() {
        let info = client(&FakeTransport::new())
            .token_info(Some("test-tenant"))
            .await;
        let info = info.unwrap();
        assert_eq!(info.tenant_id.as_deref(), Some(crate::support::TENANT));
        assert_eq!(info.user_id.as_deref(), Some("test-user"));
    }

    #[tokio::test]
    async fn test_post_error_handling() {
        for (code, expected) in [
            (401, PurviewFailure::Authentication),
            (403, PurviewFailure::Authentication),
            (429, PurviewFailure::RateLimit),
            (400, PurviewFailure::Request),
            (404, PurviewFailure::Request),
            (500, PurviewFailure::Request),
            (502, PurviewFailure::Request),
        ] {
            let code = StatusCode::from_u16(code).unwrap();
            let error = failure(status(code)).await;
            assert_eq!(PurviewFailure::of(&error), Some(expected), "{code}");
            assert_eq!(error.detail::<StatusCode>(), Some(&code));
            // The service can repeat what a person wrote.
            assert!(!error.to_string().contains("the text of the service"));
        }
    }

    #[tokio::test]
    async fn test_process_content_success() {
        let answer = json!({"id": "response-123", "protectionScopeState": "notModified"});
        let service = FakeTransport::new().reply(HttpReply::json(&answer));
        let process = FreshProcess::start();
        let response = client(&service).process_content(&question()).await.unwrap();
        assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 70)));
        assert_eq!(response.id.as_deref(), Some("response-123"));
        assert_eq!(
            response.protection_scope_state.unwrap().as_str(),
            "notModified"
        );
    }

    #[tokio::test]
    async fn test_get_protection_scopes_success() {
        let answer = json!({"scopeIdentifier": "scope-123", "value": []});
        let service = FakeTransport::new().reply(HttpReply::json(&answer));
        let response = client(&service).protection_scopes(&scopes()).await.unwrap();
        assert_eq!(response.scope_identifier.as_deref(), Some("scope-123"));
        assert_eq!(response.scopes, []);
    }

    #[tokio::test]
    async fn test_get_protection_scopes_uses_etag_header_when_present() {
        let answer = HttpReply::json(&json!({"scopeIdentifier": "scope-from-body", "value": []}));
        let answer = answer.with_header("etag", "\"etag-from-header\"");
        let service = FakeTransport::new().reply(answer);
        let response = client(&service).protection_scopes(&scopes()).await.unwrap();
        assert_eq!(
            response.scope_identifier.as_deref(),
            Some("etag-from-header")
        );
    }

    #[tokio::test]
    async fn test_post_402_returns_empty_response_when_ignore_payment_required_enabled() {
        let service = FakeTransport::new().reply(status(StatusCode::PAYMENT_REQUIRED));
        let request = ContentActivitiesRequest::from(question());
        let client = client_with(&service, &no_payment());
        let response = client.send_content_activities(&request).await.unwrap();
        assert_eq!(response.error, None);
    }

    #[tokio::test]
    async fn test_post_sets_request_and_response_correlation_id() {
        let answer = HttpReply::json(&json!({"id": "resp-1"}));
        let answer = answer.with_header("client-request-id", "corr-from-response");
        let service = FakeTransport::new().reply(answer);
        let response = client(&service).process_content(&question()).await.unwrap();
        assert_ne!(header(&service, "client-request-id").unwrap(), "");
        assert_eq!(
            response.correlation_id.as_deref(),
            Some("corr-from-response")
        );
    }

    #[tokio::test]
    async fn test_process_content_402_returns_empty_when_ignored() {
        let service = FakeTransport::new().reply(status(StatusCode::PAYMENT_REQUIRED));
        let client = client_with(&service, &no_payment());
        let response = client.process_content(&question()).await.unwrap();
        assert_eq!((response.id, response.policy_actions), (None, vec![]));
    }

    #[tokio::test]
    async fn test_post_sets_correlation_id_attribute_on_recording_span() {
        let logs = Logs::start();
        let service = FakeTransport::new().reply(HttpReply::json(&json!({"id": "resp-1"})));
        let mut request = question();
        request.correlation_id = "corr-123".to_owned();
        client(&service).process_content(&request).await.unwrap();
        assert_eq!(
            logs.spans(),
            ["purview.process_content correlation_id=corr-123"]
        );
    }

    #[tokio::test]
    async fn test_send_content_activities_success() {
        let service = FakeTransport::new().reply(HttpReply::json(&json!({"error": null})));
        let request = ContentActivitiesRequest::from(question());
        let response = client(&service)
            .send_content_activities(&request)
            .await
            .unwrap();
        assert_eq!(response.error, None);
        assert_eq!(service.bodies()[0]["userId"], "user-123");
    }

    #[tokio::test]
    async fn test_post_handles_invalid_json_response_body() {
        let service = FakeTransport::new().reply(HttpReply::status(StatusCode::OK, "not json"));
        let request = ContentActivitiesRequest::from(question());
        let response = client(&service)
            .send_content_activities(&request)
            .await
            .unwrap();
        assert_eq!(response.error, None);
    }

    #[tokio::test]
    async fn test_post_deserialization_failure_raises_purview_service_error() {
        let error = failure(HttpReply::json(&json!({"policyActions": "a private text"}))).await;
        assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Service));
        let text = format!("{error} {error:?}");
        assert!(
            text.contains("Failed to deserialize Purview response"),
            "{text}"
        );
        assert!(!text.contains("a private text"), "{text}");
    }

    #[test]
    fn test_invalid_jwt_token_format() {
        for token in ["invalid-token-without-dots", "a.%.c", "a.bm8.c"] {
            let error = TokenInfo::read(token).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert_eq!(error.to_string(), "Invalid JWT token format");
        }
    }

    #[tokio::test]
    async fn test_rate_limit_error() {
        let error = failure(status(StatusCode::TOO_MANY_REQUESTS)).await;
        assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::RateLimit));
        assert!(error.to_string().contains("Rate limited"), "{error}");
    }

    #[tokio::test]
    async fn test_generic_request_error() {
        let error = failure(status(StatusCode::INTERNAL_SERVER_ERROR)).await;
        assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Request));
        assert!(
            error.to_string().contains("Purview request failed"),
            "{error}"
        );
    }

    async fn prefer_header(inline: bool) -> Option<String> {
        let service = FakeTransport::new().reply(HttpReply::json(&json!({})));
        let mut request = question();
        request.process_inline = inline;
        client(&service).process_content(&request).await.unwrap();
        header(&service, "prefer")
    }

    #[tokio::test]
    async fn test_prefer_header_sent_when_process_inline_true() {
        assert_eq!(prefer_header(true).await.as_deref(), Some("evaluateInline"));
    }

    #[tokio::test]
    async fn test_prefer_header_not_sent_when_process_inline_false() {
        assert_eq!(prefer_header(false).await, None);
    }

    #[tokio::test]
    async fn test_scope_identifier_extraction_from_etag() {
        let answer = HttpReply::json(&json!({"value": []}));
        let service = FakeTransport::new().reply(answer.with_header("etag", "\"test-scope-id\""));
        let request = ProtectionScopesRequest::new("user1", "tenant1");
        let response = client(&service).protection_scopes(&request).await.unwrap();
        assert_eq!(response.scope_identifier.as_deref(), Some("test-scope-id"));
    }

    #[tokio::test]
    async fn test_scope_identifier_sent_as_if_none_match_header() {
        let service = FakeTransport::new().reply(HttpReply::json(&json!({})));
        let mut request = question();
        request.scope_identifier = Some("test-scope-id".to_owned());
        client(&service).process_content(&request).await.unwrap();
        assert_eq!(
            header(&service, "if-none-match").as_deref(),
            Some("test-scope-id")
        );
    }

    #[tokio::test]
    async fn test_402_payment_required_raises_exception_by_default() {
        let service = FakeTransport::new().reply(status(StatusCode::PAYMENT_REQUIRED));
        let error = client(&service)
            .protection_scopes(&scopes())
            .await
            .unwrap_err();
        assert_eq!(
            PurviewFailure::of(&error),
            Some(PurviewFailure::PaymentRequired)
        );
    }

    #[tokio::test]
    async fn test_402_payment_required_returns_empty_when_ignored() {
        let service = FakeTransport::new().reply(status(StatusCode::PAYMENT_REQUIRED));
        let client = client_with(&service, &no_payment());
        let response = client.protection_scopes(&scopes()).await.unwrap();
        assert_eq!(response.scopes, []);
    }
}
