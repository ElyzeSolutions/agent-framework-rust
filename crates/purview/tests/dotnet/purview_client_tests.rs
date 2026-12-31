use agent_framework_core::types::{Error, Result};
use agent_framework_purview::model::{
    Activity, ActivityMetadata, AppMetadata, ContentActivitiesRequest, ContentEntry,
    ContentToProcess, DeviceMetadata, PolicyLocation, ProcessContentRequest, ProtectedAppMetadata,
    ProtectionScopesRequest, PurviewContent,
};
use agent_framework_purview::{PurviewClient, PurviewFailure, PurviewSettings, TokenInfo};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::TransportError;
use http::StatusCode;
use serde_json::{Value, json};

use crate::support::{credential, person, status, token};

fn content() -> ContentToProcess {
    let app = AppMetadata {
        name: "TestApp".to_owned(),
        version: "1.0".to_owned(),
    };
    let content = PurviewContent::text("Test content");
    ContentToProcess {
        content_entries: vec![ContentEntry::conversation(
            "msg-123",
            content,
            "Test message",
        )],
        activity_metadata: ActivityMetadata {
            activity: Activity::UPLOAD_TEXT,
        },
        device_metadata: DeviceMetadata::default(),
        protected_app_metadata: ProtectedAppMetadata {
            name: app.name.clone(),
            version: app.version.clone(),
            application_location: PolicyLocation::new(PolicyLocation::APPLICATION, "app-123"),
        },
        integrated_app_metadata: app,
    }
}

fn question() -> ProcessContentRequest {
    ProcessContentRequest::new(content(), "test-user-id", "test-tenant-id")
}

fn client(service: &FakeTransport) -> PurviewClient {
    let settings = PurviewSettings::new("TestApp");
    PurviewClient::with_transport(service.clone(), credential(&person("test-user")), &settings)
}

fn answers(answer: HttpReply) -> (FakeTransport, PurviewClient) {
    let service = FakeTransport::new().reply(answer);
    let client = client(&service);
    (service, client)
}

async fn process(answer: HttpReply) -> Error {
    let mut question = question();
    question.process_inline = true;
    let (_, client) = answers(answer);
    client.process_content(&question).await.unwrap_err()
}

async fn scopes(answer: HttpReply) -> Error {
    let request = ProtectionScopesRequest::new("test-user-id", "test-tenant-id");
    let (_, client) = answers(answer);
    client.protection_scopes(&request).await.unwrap_err()
}

async fn record(answer: HttpReply) -> Error {
    let (_, client) = answers(answer);
    let request = ContentActivitiesRequest::from(question());
    client.send_content_activities(&request).await.unwrap_err()
}

#[track_caller]
fn assert_failure(error: &Error, expected: PurviewFailure) {
    assert_eq!(PurviewFailure::of(error), Some(expected), "{error}");
}

fn no_connection() -> HttpReply {
    HttpReply::Fail(agent_framework_transport::TransportErrorKind::Connect)
}

#[track_caller]
fn assert_no_connection(error: &Error, text: &str) {
    assert_failure(error, PurviewFailure::Request);
    assert_eq!(error.message(), text);
    assert!(error.downcast_ref::<TransportError>().is_some());
}

fn not_json() -> HttpReply {
    HttpReply::status(StatusCode::OK, "invalid json")
}

#[track_caller]
fn assert_not_json(error: &Error, name: &str) {
    assert_failure(error, PurviewFailure::Service);
    let text = format!("Failed to deserialize Purview response of {name}.");
    assert_eq!(error.message(), text);
    assert!(error.downcast_ref::<serde_json::Error>().is_some());
}

#[tokio::test]
async fn get_user_info_from_token_async_uses_requested_tenant_and_only_attributes_user_tokens_async()
 {
    let user =
        json!({"idtyp": "user", "oid": "test-user", "tid": "test-tenant", "appid": "test-app"});
    let app = json!({"idtyp": "app", "oid": "service-principal", "tid": "test-tenant", "appid": "test-app"});
    for (claims, requested, [user_id, tenant_id, client_id]) in [
        (
            &user,
            Some("requested-tenant"),
            [Some("test-user"), Some("test-tenant"), Some("test-app")],
        ),
        (&app, None, [None, Some("test-tenant"), Some("test-app")]),
        (&json!({}), None, [None, None, None]),
    ] {
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut settings = PurviewSettings::new("TestApp");
        settings.graph_address = "https://graph.example.invalid/v1.0/".to_owned();
        let service = FakeTransport::new();
        let credential = Recorded {
            asked: std::sync::Arc::clone(&asked),
            token: token(claims),
        };
        let client = PurviewClient::with_transport(service.clone(), credential, &settings);
        let info = client.token_info(requested).await.unwrap();
        let expected = TokenInfo {
            user_id: user_id.map(Into::into),
            tenant_id: tenant_id.map(Into::into),
            client_id: client_id.map(Into::into),
        };
        assert_eq!(info, expected);
        assert_eq!(info.is_user_token(), user_id.is_some());
        let scope = "https://graph.example.invalid/.default".to_owned();
        let once = [(scope, requested.map(str::to_owned))];
        assert_eq!(*asked.lock().unwrap(), once);
        assert_eq!(service.paths(), Vec::<String>::new());
    }
}

type Asked = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;

/// Keeps the scope and the tenant of each token.
struct Recorded {
    asked: Asked,
    token: String,
}

impl Recorded {
    fn give(&self, scope: &str, tenant: Option<&str>) -> TokenFuture<'_> {
        let asked = (scope.to_owned(), tenant.map(str::to_owned));
        self.asked.lock().unwrap().push(asked);
        Box::pin(std::future::ready(Ok(self.token.clone())))
    }
}

type TokenFuture<'a> =
    agent_framework_core::BoxFuture<'a, Result<String, agent_framework_transport::CredentialError>>;

impl agent_framework_transport::TokenCredential for Recorded {
    fn token<'a>(&'a self, scope: &'a str) -> TokenFuture<'a> {
        self.give(scope, None)
    }

    fn token_of_tenant<'a>(&'a self, scope: &'a str, tenant: &'a str) -> TokenFuture<'a> {
        self.give(scope, Some(tenant))
    }
}

#[tokio::test]
async fn successful_endpoint_response_with_json_null_is_rejected_async() {
    let null = || HttpReply::json(&Value::Null);
    for (error, name) in [
        (process(null()).await, "ProcessContent"),
        (scopes(null()).await, "ProtectionScopes"),
        (record(null()).await, "ContentActivities"),
    ] {
        assert_failure(&error, PurviewFailure::Service);
        assert!(error.to_string().contains(name), "{error}");
        assert!(error.downcast_ref::<serde_json::Error>().is_none());
    }
}

/// The service took a content that nobody waits for. There can be no body.
#[tokio::test]
async fn process_content_async_with_accepted_status_returns_success_response_async() {
    for body in [r#"{"id": "test-id"}"#, ""] {
        let (_, client) = answers(HttpReply::status(StatusCode::ACCEPTED, body));
        let response = client.process_content(&question()).await.unwrap();
        assert_eq!(response.id.is_some(), !body.is_empty());
        assert_eq!(response.policy_actions, []);
    }
}

#[tokio::test]
async fn process_content_async_with_invalid_json_response_throws_purview_exception_async() {
    assert_not_json(&process(not_json()).await, "ProcessContent");
}

#[tokio::test]
async fn process_content_async_with_http_request_exception_throws_purview_request_exception_async()
{
    let error = process(no_connection()).await;
    assert_no_connection(&error, "Http error occurred while processing content.");
}

#[tokio::test]
async fn get_protection_scopes_async_with_rate_limit_error_throws_purview_rate_limit_exception_async()
 {
    let error = scopes(status(StatusCode::TOO_MANY_REQUESTS)).await;
    assert_failure(&error, PurviewFailure::RateLimit);
}

#[tokio::test]
async fn get_protection_scopes_async_with_unauthorized_error_throws_purview_authentication_exception_async()
 {
    let error = scopes(status(StatusCode::UNAUTHORIZED)).await;
    assert_failure(&error, PurviewFailure::Authentication);
}

#[tokio::test]
async fn get_protection_scopes_async_with_invalid_json_response_throws_purview_exception_async() {
    assert_not_json(&scopes(not_json()).await, "ProtectionScopes");
}

#[tokio::test]
async fn get_protection_scopes_async_with_http_request_exception_throws_purview_request_exception_async()
 {
    let error = scopes(no_connection()).await;
    let text = "Http error occurred while retrieving protection scopes.";
    assert_no_connection(&error, text);
}

#[tokio::test]
async fn send_content_activities_async_with_error_returns_response_with_error_async() {
    let error = json!({"code": "InvalidRequest", "message": "The request is invalid"});
    let body = json!({ "error": error }).to_string();
    let (_, client) = answers(HttpReply::status(StatusCode::CREATED, body));
    let request = ContentActivitiesRequest::from(question());
    let response = client.send_content_activities(&request).await.unwrap();
    let error = response.error.unwrap();
    assert_eq!(error.code.as_deref(), Some("InvalidRequest"));
    assert_eq!(error.message.as_deref(), Some("The request is invalid"));
}

#[tokio::test]
async fn send_content_activities_async_with_rate_limit_error_throws_purview_rate_limit_exception_async()
 {
    let error = record(status(StatusCode::TOO_MANY_REQUESTS)).await;
    assert_failure(&error, PurviewFailure::RateLimit);
}

#[tokio::test]
async fn send_content_activities_async_with_unauthorized_error_throws_purview_authentication_exception_async()
 {
    let error = record(status(StatusCode::UNAUTHORIZED)).await;
    assert_failure(&error, PurviewFailure::Authentication);
}

#[tokio::test]
async fn send_content_activities_async_with_bad_request_error_throws_purview_request_exception_async()
 {
    let error = record(status(StatusCode::BAD_REQUEST)).await;
    assert_failure(&error, PurviewFailure::Request);
}

#[tokio::test]
async fn send_content_activities_async_with_http_request_exception_throws_purview_request_exception_async()
 {
    let error = record(no_connection()).await;
    let text = "Http error occurred while creating content activities.";
    assert_no_connection(&error, text);
}

#[test]
fn serialize_content_activities_request_emits_file_metadata_and_omits_request_routing_fields() {
    let mut question = question();
    let mut entry = ContentEntry::file(
        "document-id",
        PurviewContent::text("Test content"),
        "notes.txt",
        Some("file-owner".to_owned()),
    );
    entry.is_truncated = true;
    question.content.content_entries = vec![entry];
    let mut record = ContentActivitiesRequest::from(question);
    record.scope_identifier = Some("test-scope".to_owned());
    let json = serde_json::to_value(record).unwrap();
    assert_eq!(
        (json.get("tenantId"), json.get("correlationId")),
        (None, None)
    );
    assert_eq!(json["scopeIdentifier"], "test-scope");
    let entries = json["contentMetadata"]["contentEntries"]
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0]["@odata.type"],
        "microsoft.graph.processFileMetadata"
    );
    assert_eq!(entries[0]["ownerId"], "file-owner");
    assert_eq!(entries[0]["isTruncated"], true);
}
