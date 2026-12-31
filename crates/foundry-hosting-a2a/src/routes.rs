//! The routes, and what the headers of a request say.

use std::sync::Arc;

use agent_framework_a2a::protocol::AgentCard;
use agent_framework_a2a::server::StaticAgentCard;
use agent_framework_a2a::server::agent_card::agent_card_router;
use agent_framework_a2a::server::jsonrpc::jsonrpc_router;
use agent_framework_foundry_hosting::{ErrorSource, request_context};
use agent_framework_hosting::web::json;
use axum::Router;
use axum::extract::{Query, Request};
use axum::middleware::{Next, from_fn};
use axum::response::Response;
use http::{HeaderMap, HeaderName, HeaderValue, Uri};
use serde_json::json;

use crate::caller::{SUPPORTED, VERSION, in_request};
use crate::handler::Handler;

/// The service sends a request of A2A to the first place, and one of the Invocations protocol to the second one.
const PLACES: [&str; 2] = ["/a2a", "/invocations/a2a"];

pub(crate) fn routes(handler: Handler, card: &AgentCard) -> Router {
    let handler = Arc::new(handler);
    let card = Arc::new(StaticAgentCard::new(card.clone()));
    let rpc = jsonrpc_router(handler)
        .merge(agent_card_router(card))
        .layer(from_fn(identify));
    PLACES.iter().fold(Router::new(), |routes, place| {
        routes.nest(place, rpc.clone())
    })
}

/// Reads who asks, and says of each refused request whose mistake it is.
async fn identify(request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    let mut response = match request_context(&parts) {
        Ok(context) => {
            let versions = versions(&parts.headers, &parts.uri);
            write_versions(&mut parts.headers, versions);
            in_request(context, next.run(Request::from_parts(parts, body))).await
        }
        Err(error) => {
            let code = error.code.unwrap_or("invalid_request".into());
            json(
                error.status,
                &json!({"error": {"message": error.message, "code": code}}),
            )
        }
    };
    let status = response.status();
    if status.is_client_error() {
        ErrorSource::User.mark(&mut response);
    } else if status.is_server_error() {
        ErrorSource::Upstream.mark(&mut response);
    }
    response
}

/// The different versions that a request names, in its headers and its address.
fn versions(headers: &HeaderMap, uri: &Uri) -> Vec<HeaderValue> {
    let from_query = Query::<Vec<(String, String)>>::try_from_uri(uri);
    let from_query = from_query.map_or_default(|Query(pairs)| pairs);
    let from_query = from_query
        .into_iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case(VERSION))
        // A text that no header can have is no version either.
        .map(|(_, value)| {
            HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static("unreadable"))
        });
    let mut versions: Vec<HeaderValue> = Vec::new();
    for version in headers.get_all(VERSION).iter().cloned().chain(from_query) {
        if !version.is_empty() && !versions.contains(&version) {
            versions.push(version);
        }
    }
    versions
}

/// The SDK looks only at the first version. When there are more, the first one is good for it, and the handler then sees the conflict.
fn write_versions(headers: &mut HeaderMap, versions: Vec<HeaderValue>) {
    let name = HeaderName::from_static(VERSION);
    headers.remove(&name);
    if versions.len() > 1 {
        headers.append(&name, HeaderValue::from_static(SUPPORTED));
    }
    for version in versions {
        headers.append(&name, version);
    }
}
