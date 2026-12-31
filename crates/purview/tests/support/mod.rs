//! A fake Microsoft Graph, and tokens that say who asks.

pub mod play;

use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{Message, Result};
use agent_framework_purview::model::Activity;
use agent_framework_purview::{
    PolicyCheck as _, PurviewAppLocation, PurviewClient, PurviewLocationType, PurviewProcessor,
    PurviewSettings, Verdict,
};
use agent_framework_testkit::{FakeTransport, HttpReply};
use agent_framework_transport::{BoxFuture, CredentialError, TokenCredential, TransportRequest};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http::StatusCode;
use serde_json::{Value, json};

pub const TENANT: &str = "12345678-1234-1234-1234-123456789012";
pub const USER: &str = "12345678-1234-1234-1234-123456789012";
pub const PROCESS: &str = "/processContent";
pub const SCOPES: &str = "/compute";
pub const ACTIVITIES: &str = "/contentActivities";
pub const APPLICATION: &str = "microsoft.graph.policyLocationApplication";
pub const URL: &str = "microsoft.graph.policyLocationUrl";

/// The service. Each request of one kind gets the same answer.
#[derive(Clone)]
pub struct Graph(pub FakeTransport);

pub struct Answers {
    pub process: HttpReply,
    pub scopes: HttpReply,
    pub activities: HttpReply,
}

impl Default for Answers {
    fn default() -> Self {
        Self {
            process: HttpReply::json(&json!({"id": "ok", "protectionScopeState": "notModified"})),
            scopes: HttpReply::json(&json!({"value": []})),
            activities: HttpReply::json(&json!({"error": null})),
        }
    }
}

impl Graph {
    pub fn new(answers: Answers) -> Self {
        let decide = move |request: &TransportRequest| {
            if request.path.ends_with(PROCESS) {
                answers.process.clone()
            } else if request.path.ends_with(SCOPES) {
                answers.scopes.clone()
            } else {
                answers.activities.clone()
            }
        };
        Self(FakeTransport::new().otherwise(HttpReply::decide(decide)))
    }

    /// A service with these scopes.
    pub fn with_scopes(scopes: &Value) -> Self {
        Self::new(Answers {
            scopes: HttpReply::json(&json!({"scopeIdentifier": "scope-123", "value": scopes})),
            ..Answers::default()
        })
    }

    pub fn requests(&self, part: &str) -> Vec<TransportRequest> {
        let mut sent = self.0.sent();
        sent.retain(|request| request.path.ends_with(part));
        sent
    }

    pub fn count(&self, part: &str) -> usize {
        self.requests(part).len()
    }

    /// The contents of all requests that ask for a decision.
    pub fn contents(&self) -> Vec<Value> {
        let requests = self.requests(PROCESS);
        let entry = |request: &TransportRequest| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let entries = body["contentToProcess"]["contentEntries"]
                .as_array()
                .unwrap();
            assert_eq!(entries.len(), 1);
            entries[0]["content"].clone()
        };
        requests.iter().map(entry).collect()
    }

    /// The people of all requests that ask for a decision.
    pub fn users(&self) -> Vec<String> {
        let requests = self.requests(PROCESS);
        let user = |request: &TransportRequest| request.path.split('/').nth(1).unwrap().to_owned();
        requests.iter().map(user).collect()
    }

    pub fn client(&self, claims: &Value, settings: &PurviewSettings) -> PurviewClient {
        PurviewClient::with_transport(self.0.clone(), credential(claims), settings)
    }

    pub fn processor(&self, claims: &Value, settings: PurviewSettings) -> PurviewProcessor {
        PurviewProcessor::new(self.client(claims, &settings), settings)
    }
}

/// An answer that is different each time. The last one stays.
pub fn one_after_another(replies: Vec<HttpReply>) -> HttpReply {
    let count = AtomicUsize::new(0);
    HttpReply::decide(move |_| {
        let index = count.fetch_add(1, Ordering::SeqCst).min(replies.len() - 1);
        replies[index].clone()
    })
}

pub fn status(status: StatusCode) -> HttpReply {
    HttpReply::status(status, "the text of the service")
}

pub fn token(claims: &Value) -> String {
    format!(
        "header.{}.signature",
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

/// Gives the same token for each tenant.
struct SameToken(String);

impl TokenCredential for SameToken {
    fn token<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<String, CredentialError>> {
        Box::pin(async { Ok(self.0.clone()) })
    }

    fn token_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<String, CredentialError>> {
        self.token(scope)
    }
}

pub fn credential(claims: &Value) -> impl TokenCredential + use<> {
    SameToken(token(claims))
}

/// The token of a person.
pub fn person(user_id: &str) -> Value {
    json!({"idtyp": "user", "oid": user_id, "tid": TENANT, "appid": TENANT})
}

/// The token of an application.
pub fn application() -> Value {
    json!({"idtyp": "app", "oid": "service-principal", "tid": TENANT, "appid": TENANT})
}

pub fn settings() -> PurviewSettings {
    settings_at(PurviewLocationType::Application, "app-id")
}

pub fn settings_at(kind: PurviewLocationType, value: &str) -> PurviewSettings {
    let mut settings = PurviewSettings::new("Test App");
    settings.tenant_id = Some(TENANT.to_owned());
    settings.app_location = Some(PurviewAppLocation::new(kind, value));
    settings
}

/// A scope for uploads of a text.
pub fn scope(kind: &str, value: &str, mode: &str, actions: &Value) -> Value {
    json!({
        "activities": "uploadText",
        "locations": [{"@odata.type": format!("#{kind}"), "value": value}],
        "executionMode": mode,
        "policyActions": actions,
    })
}

pub async fn upload(processor: &PurviewProcessor, messages: &[Message]) -> Result<Verdict> {
    upload_as(processor, messages, None).await
}

pub async fn upload_as(
    processor: &PurviewProcessor,
    messages: &[Message],
    user_id: Option<&str>,
) -> Result<Verdict> {
    let messages: Vec<_> = messages.iter().collect();
    processor
        .check(&messages, &Activity::UPLOAD_TEXT, None, user_id)
        .await
}

/// Reads the scopes into the cache with one message.
pub async fn warm(processor: &PurviewProcessor) {
    upload(processor, &[Message::user("warm")]).await.unwrap();
    processor.finish().await;
}
