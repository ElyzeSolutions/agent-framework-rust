//! The requests that the screen wants to send to the service of `OpenAI`.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{sse, web};
use axum::response::Response;
use futures_util::{StreamExt as _, stream};
use http::{HeaderMap, StatusCode};
use serde_json::Value;

use super::Site;
use super::responses::stream_answer;
use crate::proxy::ServiceFailure;
use crate::refusal::{Answer, Refusal};

/// The screen asks for the service with a header.
pub(super) fn wants_proxy(headers: &HeaderMap) -> bool {
    headers
        .get("x-proxy-backend")
        .is_some_and(|value| value == "openai")
}

fn refused(failure: &ServiceFailure) -> Refusal {
    Refusal {
        status: failure.status.unwrap_or(StatusCode::BAD_GATEWAY),
        body: failure.body(),
    }
}

pub(super) async fn run(site: &Site, body: Value) -> Answer<Response> {
    let Some(proxy) = site.proxy.clone() else {
        let text = "OpenAI proxy mode not configured. Set OPENAI_API_KEY environment variable.";
        return Err(Refusal::invalid(StatusCode::SERVICE_UNAVAILABLE, text));
    };
    let Value::Object(request) = body else {
        let status = StatusCode::UNPROCESSABLE_ENTITY;
        return Err(Refusal::detail(status, "The request must be an object"));
    };
    if request.get("stream") == Some(&Value::Bool(true)) {
        let end = stream::iter([sse::DONE.to_owned()]);
        return Ok(stream_answer(site, proxy.stream(request).chain(end), None));
    }
    let response = proxy.respond(request).await;
    let response = response.map_err(|failure| refused(&failure))?;
    Ok(web::json(StatusCode::OK, &response))
}

pub(super) async fn create_conversation(site: &Site, body: &JsonMap) -> Answer<Response> {
    let proxy = site.proxy.as_ref();
    let proxy = proxy.ok_or_else(|| refused(&ServiceFailure::not_configured()))?;
    let conversation = proxy.create_conversation(body.get("metadata")).await;
    let conversation = conversation.map_err(|failure| refused(&failure))?;
    Ok(web::json(StatusCode::OK, &conversation))
}
