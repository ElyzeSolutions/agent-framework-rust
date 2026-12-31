//! The routes.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_foundry_hosting::{ErrorSource, error_response, headers, request_context};
use agent_framework_hosting::sse;
use agent_framework_hosting::web::{json, read_body};
use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::{get, post};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use serde_json::{Value, json};

use crate::common::{Common, Invoke};
use crate::failure::Failure;
use crate::request::{InvocationRequest, new_id, place, plain_id};

const INVOCATION_ID: HeaderName = HeaderName::from_static("x-agent-invocation-id");
const SESSION_ID: HeaderName = HeaderName::from_static(headers::SESSION_ID);

pub(crate) fn routes<H: Invoke>(host: Arc<H>) -> Router {
    let missing = |text: &'static str| get(move || async move { not_found(text) });
    Router::new()
        .route("/invocations", post(invoke::<H>))
        // Each turn ends with its answer, so there is nothing to read or to stop later.
        .route(
            "/invocations/{id}",
            get(|| async { not_found("get_invocation not implemented") }),
        )
        .route(
            "/invocations/{id}/cancel",
            post(|| async { not_found("cancel_invocation not implemented") }),
        )
        .route("/invocations/docs/openapi.json", get(openapi::<H>))
        .route(
            "/invocations/docs/asyncapi.json",
            missing("No AsyncAPI (JSON) spec registered"),
        )
        .route(
            "/invocations/docs/asyncapi.yaml",
            missing("No AsyncAPI (YAML) spec registered"),
        )
        .with_state(host)
}

fn not_found(text: &str) -> Response {
    error_response(StatusCode::NOT_FOUND, "not_found", text, ErrorSource::User)
}

async fn openapi<H: Invoke>(State(host): State<Arc<H>>) -> Response {
    match &host.common().settings.openapi {
        Some(description) => json(StatusCode::OK, description),
        None => not_found("No OpenAPI spec registered"),
    }
}

/// Every answer names the call, and the session as soon as the host knows it.
async fn invoke<H: Invoke>(State(host): State<Arc<H>>, request: Request) -> Response {
    let id = invocation_id(request.headers());
    let mut session = None;
    let answer = answer(host, request, &id, &mut session).await;
    let mut response = answer.unwrap_or_else(|failure| failure.to_response());
    let ids = [(INVOCATION_ID, Some(id)), (SESSION_ID, session)];
    for (name, id) in ids {
        if let Some(value) = id.and_then(|id| HeaderValue::from_str(&id).ok()) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn invocation_id(headers: &HeaderMap) -> Arc<str> {
    let given = headers.get(INVOCATION_ID);
    let given = given.and_then(|id| plain_id(id.to_str().ok()?));
    given.map_or_else(|| new_id().into(), Into::into)
}

async fn answer<H: Invoke>(
    host: Arc<H>,
    request: Request,
    id: &Arc<str>,
    session: &mut Option<Arc<str>>,
) -> Result<Response, Failure> {
    let (parts, body) = request.into_parts();
    let mut context = request_context(&parts)?;
    let common = host.common();
    let place = place(&common.config.now(), &parts.uri, &mut context).inspect_err(Failure::log)?;
    *session = Some(Arc::clone(&place.session));
    let body = read_body(&parts, body, &common.settings.limits).await?;
    let request = InvocationRequest {
        context,
        invocation_id: Arc::clone(id),
        headers: parts.headers,
        uri: parts.uri,
        body,
    };
    host.answer(Arc::new(request), place).await
}

/// Without a time the caller gets no comments in a silent stream.
pub(crate) fn silence(common: &Common) -> Duration {
    // Without a pause the host would write comments all the time.
    let silence = common.config.now().silence;
    let silence = silence.filter(|silence| !silence.is_zero());
    silence.unwrap_or(Duration::MAX)
}

pub(crate) fn event(name: &str, data: &Value) -> String {
    // A JSON value always has a text.
    sse::event(name, data).unwrap_or_default()
}

/// The last event of a turn that ended normally.
pub(crate) fn done(session: &str) -> String {
    event("done", &json!({"session_id": session}))
}
