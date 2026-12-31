//! Talks to Microsoft Graph.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, Result};
use agent_framework_transport::{TokenCredential, Transport, TransportRequest};
use http::header::{AUTHORIZATION, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tracing::{Instrument as _, Span, debug, info_span};
use uuid::Uuid;

use crate::model::{
    ContentActivitiesRequest, ContentActivitiesResponse, ProcessContentRequest,
    ProcessContentResponse, ProtectionScopesRequest, ProtectionScopesResponse,
};
use crate::{PurviewFailure, PurviewSettings, TokenInfo};

/// The longest time for one request.
const TIME_LIMIT: Duration = Duration::from_secs(10);
/// The most bytes of an answer.
const LONGEST_ANSWER: usize = 16 * 1024 * 1024;
/// The longest id that goes into a header.
const LONGEST_ID: usize = 256;
const REQUEST_ID: HeaderName = HeaderName::from_static("client-request-id");
const PREFER: HeaderName = HeaderName::from_static("prefer");
const ID: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Sends the requests of Purview to Microsoft Graph. A copy uses the same connections.
#[derive(Clone)]
pub struct PurviewClient {
    transport: Arc<dyn Transport>,
    credential: Arc<dyn TokenCredential>,
    scope: Arc<str>,
    ignore_payment_required: bool,
    time_limit: Duration,
}

/// What is different in the three requests.
struct Call<'a, B> {
    /// The name in an error.
    name: &'static str,
    /// The error when the service did not answer.
    no_answer: &'static str,
    user_id: &'a str,
    path: &'static str,
    correlation_id: &'a str,
    headers: HeaderMap,
    token: String,
    body: &'a B,
    on_bad_json: OnBadJson,
}

/// What an answer means that is not JSON.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnBadJson {
    /// Nobody knows what the policies say.
    Fail,
    /// The service said only that it got the content. An empty body is fine, another text is not.
    FailWithText,
    /// The answer has nothing that matters.
    Ignore,
}

impl PurviewClient {
    /// Sends with a transport of your program. Its address is the one of Graph with the version, and the client adds the token.
    pub fn with_transport(
        transport: impl Transport + 'static,
        credential: impl TokenCredential + 'static,
        settings: &PurviewSettings,
    ) -> Self {
        Self {
            transport: Arc::new(transport),
            credential: Arc::new(credential),
            scope: settings.token_scope().into(),
            ignore_payment_required: settings.ignore_payment_required,
            time_limit: TIME_LIMIT,
        }
    }

    /// Changes the longest time for one request. The default is 10 seconds.
    #[must_use]
    pub fn with_time_limit(mut self, limit: Duration) -> Self {
        self.time_limit = limit;
        self
    }

    /// Who asks, as the token of the credential says it.
    ///
    /// # Errors
    ///
    /// The credential gives no token, or the token is not a JWT.
    pub async fn token_info(&self, tenant_id: Option<&str>) -> Result<TokenInfo> {
        TokenInfo::read(&self.token(tenant_id).await?)
    }

    /// Asks whether a content is allowed.
    ///
    /// # Errors
    ///
    /// The service did not answer, refused the request, or gave an answer that nobody can read.
    pub async fn process_content(
        &self,
        request: &ProcessContentRequest,
    ) -> Result<ProcessContentResponse> {
        let work = async {
            let mut headers = HeaderMap::new();
            if let Some(scopes) = &request.scope_identifier {
                let scopes = HeaderValue::from_str(scopes).map_err(|_| {
                    let text = "The id of the scopes has letters that are not possible.";
                    PurviewFailure::Request.error(text)
                })?;
                headers.insert(IF_NONE_MATCH, scopes);
            }
            if request.process_inline {
                headers.insert(PREFER, HeaderValue::from_static("evaluateInline"));
            }
            let call = Call {
                name: "ProcessContent",
                no_answer: "Http error occurred while processing content.",
                user_id: &request.user_id,
                path: "processContent",
                correlation_id: &request.correlation_id,
                headers,
                token: self.token(Some(&request.tenant_id)).await?,
                body: request,
                on_bad_json: if request.process_inline {
                    OnBadJson::Fail
                } else {
                    OnBadJson::FailWithText
                },
            };
            let (mut response, headers): (ProcessContentResponse, _) = self.post(call).await?;
            response.correlation_id = correlation_id(&headers);
            Ok(response)
        };
        let id = &request.correlation_id;
        work.instrument(info_span!("purview.process_content", correlation_id = %id))
            .await
    }

    /// Asks which policies are for a person.
    ///
    /// # Errors
    ///
    /// The service did not answer, refused the request, or gave an answer that nobody can read.
    pub async fn protection_scopes(
        &self,
        request: &ProtectionScopesRequest,
    ) -> Result<ProtectionScopesResponse> {
        let work = async {
            let call = Call {
                name: "ProtectionScopes",
                no_answer: "Http error occurred while retrieving protection scopes.",
                user_id: &request.user_id,
                path: "protectionScopes/compute",
                correlation_id: &request.correlation_id,
                headers: HeaderMap::new(),
                token: self.token(None).await?,
                body: request,
                on_bad_json: OnBadJson::Fail,
            };
            let (mut response, headers): (ProtectionScopesResponse, _) = self.post(call).await?;
            response.correlation_id = correlation_id(&headers);
            let version = headers.get(ETAG).and_then(|tag| tag.to_str().ok());
            if let Some(version) = version {
                response.scope_identifier = Some(version.trim_matches('"').to_owned());
            }
            Ok(response)
        };
        let id = &request.correlation_id;
        work.instrument(info_span!("purview.get_protection_scopes", correlation_id = %id))
            .await
    }

    /// Writes a record of a content that no policy is for.
    ///
    /// # Errors
    ///
    /// The service did not answer or refused the record.
    pub async fn send_content_activities(
        &self,
        request: &ContentActivitiesRequest,
    ) -> Result<ContentActivitiesResponse> {
        let work = async {
            let call = Call {
                name: "ContentActivities",
                no_answer: "Http error occurred while creating content activities.",
                user_id: &request.user_id,
                path: "activities/contentActivities",
                correlation_id: &request.correlation_id,
                headers: HeaderMap::new(),
                token: self.token(None).await?,
                body: request,
                on_bad_json: OnBadJson::Ignore,
            };
            let (mut response, headers): (ContentActivitiesResponse, _) = self.post(call).await?;
            response.correlation_id = correlation_id(&headers);
            Ok(response)
        };
        let id = &request.correlation_id;
        work.instrument(info_span!("purview.send_content_activities", correlation_id = %id))
            .await
    }

    /// Each piece of work starts here.
    async fn token(&self, tenant_id: Option<&str>) -> Result<String> {
        mark_feature_used(features::PURVIEW);
        let token = match tenant_id {
            Some(tenant) => self.credential.token_of_tenant(&self.scope, tenant).await,
            None => self.credential.token(&self.scope).await,
        };
        token.map_err(|error| {
            let text = "There is no token for Purview.";
            PurviewFailure::Authentication
                .error(text)
                .with_source(error)
        })
    }

    async fn post<B: Serialize + Sync, R: DeserializeOwned + Default>(
        &self,
        call: Call<'_, B>,
    ) -> Result<(R, HeaderMap)> {
        let request = make_request(&call)?;
        let exchange = async {
            let answer = self.transport.send(request).await?;
            let body = answer.body.read(LONGEST_ANSWER).await;
            // The text of a refusal does not matter, so a broken one does not hide the status.
            let body = if answer.status.is_success() {
                body?
            } else {
                body.unwrap_or_default()
            };
            Ok((answer.status, answer.headers, body))
        };
        let failed = |source: agent_framework_transport::CredentialError| {
            PurviewFailure::Request
                .error(call.no_answer)
                .with_source(source)
        };
        let answer = tokio::time::timeout(self.time_limit, exchange).await;
        let answer = answer.map_err(|late| failed(late.into()))?;
        let (status, headers, body) = answer
            .map_err(|error: agent_framework_transport::TransportError| failed(error.into()))?;
        if status == StatusCode::PAYMENT_REQUIRED && self.ignore_payment_required {
            return Ok((R::default(), headers));
        }
        check_status(status)?;
        read_answer(&call, &body).map(|answer| (answer, headers))
    }
}

fn make_request<B: Serialize>(call: &Call<'_, B>) -> Result<TransportRequest> {
    // Such an id would change the folder of the address.
    if call.user_id.chars().all(|letter| letter == '.') {
        return Err(PurviewFailure::Request.error("The id of the user is not possible."));
    }
    let path = format!(
        "users/{}/dataSecurityAndGovernance/{}",
        utf8_percent_encode(call.user_id, ID),
        call.path
    );
    let body = serde_json::to_vec(call.body).map_err(|error| {
        let text = "The request for Purview has no JSON form.";
        PurviewFailure::Request.error(text).with_source(error)
    })?;
    let mut request = TransportRequest::new(Method::POST, path, body);
    request.headers = call.headers.clone();
    let mut token = HeaderValue::from_str(&format!("Bearer {}", call.token)).map_err(|_| {
        let text = "The token for Purview has letters that are not possible.";
        PurviewFailure::Authentication.error(text)
    })?;
    token.set_sensitive(true);
    request.headers.insert(AUTHORIZATION, token);
    let json = HeaderValue::from_static("application/json");
    request.headers.insert(CONTENT_TYPE, json);
    let id = request_id(call.correlation_id);
    if let Ok(text) = id.to_str() {
        // Safe in a span: `text` is the id of the request.
        Span::current().record("correlation_id", text);
        // Safe in a log: `text` is the id of the request.
        debug!(correlation_id = text, "request to Purview: {}", call.name);
    }
    request.headers.insert(REQUEST_ID, id);
    Ok(request)
}

/// The id for the header. The id of a conversation can have any letters and any length, and then it gets a new one here.
fn request_id(id: &str) -> HeaderValue {
    let possible = !id.is_empty() && id.len() <= LONGEST_ID;
    let given = possible.then(|| HeaderValue::from_str(id).ok()).flatten();
    given.unwrap_or_else(|| {
        let id = Uuid::new_v4().to_string();
        // A UUID has only letters, digits and `-`.
        HeaderValue::from_str(&id).unwrap_or(HeaderValue::from_static("unknown"))
    })
}

fn correlation_id(headers: &HeaderMap) -> Option<String> {
    let id = headers.get(REQUEST_ID)?.to_str().ok()?;
    Some(id.to_owned())
}

/// The text of the service can repeat what a person wrote, so it is not in the error.
fn check_status(status: StatusCode) -> Result<()> {
    let number = status.as_u16();
    let (failure, text) = match number {
        200..=202 => return Ok(()),
        401 | 403 => (PurviewFailure::Authentication, "Auth failure"),
        402 => (PurviewFailure::PaymentRequired, "Payment required"),
        429 => (PurviewFailure::RateLimit, "Rate limited"),
        _ => (PurviewFailure::Request, "Purview request failed"),
    };
    let error = failure.error(format!("{text} {number}."));
    Err(error.with_detail::<StatusCode>(status))
}

fn read_answer<B, R: DeserializeOwned + Default>(call: &Call<'_, B>, body: &[u8]) -> Result<R> {
    let unreadable = || -> Error {
        let text = format!("Failed to deserialize Purview response of {}.", call.name);
        PurviewFailure::Service.error(text)
    };
    let is_blank = body.trim_ascii().is_empty();
    match serde_json::from_slice(body) {
        // The error of the types can repeat a value of the answer, so it is not a source.
        Ok(Value::Null) => Err(unreadable()),
        Ok(json) => serde_json::from_value(json).map_err(|_| unreadable()),
        Err(_) if call.on_bad_json == OnBadJson::Ignore => Ok(R::default()),
        Err(_) if call.on_bad_json == OnBadJson::FailWithText && is_blank => Ok(R::default()),
        Err(error) => Err(unreadable().with_source(error)),
    }
}

#[cfg(feature = "reqwest")]
impl PurviewClient {
    /// Sends with the ready transport to the address in the settings.
    ///
    /// # Errors
    ///
    /// The address is not a URL.
    pub fn new(
        credential: impl TokenCredential + 'static,
        settings: &PurviewSettings,
    ) -> Result<Self> {
        let transport = agent_framework_transport::HttpTransport::new(&settings.graph_address);
        let transport = transport.map_err(|error| {
            let text = "The address of Microsoft Graph is not possible.";
            Error::new(agent_framework_core::types::ErrorKind::InvalidValue, text)
                .with_source(error)
        })?;
        Ok(Self::with_transport(transport, credential, settings))
    }
}

impl fmt::Debug for PurviewClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PurviewClient")
            .field("address", &self.transport.server_address())
            .field("scope", &self.scope)
            .field("time_limit", &self.time_limit)
            .finish_non_exhaustive()
    }
}
