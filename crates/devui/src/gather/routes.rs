//! The routes of the server in front of the others.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_hosting::web::{self, read_body};
use agent_framework_transport::TransportRequest;
use axum::Router;
use axum::extract::{Path, Request, State};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::Response;
use axum::routing::{any, get, post};
use bytes::Bytes;
use futures_util::future::join_all;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::time::timeout;

use super::Site;
use super::backend::{Backend, find, find_path, safe_path};
use super::forward::{Forward, Trace, add_token, forward};
use crate::access::{frame, guard};
use crate::json::Json as _;
use crate::refusal::{Answer, Refusal};
use crate::server::assets;
use crate::server::body::{query, with_query};

/// How long a server has to give its list.
const LIST_TIME: Duration = Duration::from_secs(10);
/// The most bytes of a list.
const LARGEST_LIST: usize = 16 * 1024 * 1024;

type Shared = State<Arc<Site>>;

pub(super) fn router(site: Arc<Site>) -> Router {
    let access = Arc::clone(&site.access);
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/meta", get(meta))
        .route("/v1/entities", get(entities))
        .route("/v1/entities/{*path}", get(entity).post(entity))
        .route("/v1/responses", post(responses))
        .route("/v1/responses/{id}", get(response))
        .route("/v1/responses/{id}/cancel", post(response))
        .route("/v1/responses/{id}/traces", get(traces))
        .route("/v1/conversations", any(conversations))
        .route("/v1/conversations/{*path}", any(conversations));
    if site.has_screen {
        router = router.fallback(get(assets::file));
    }
    router
        .layer(from_fn_with_state(access, guard))
        .layer(from_fn(frame))
        .with_state(site)
}

async fn health() -> Response {
    web::json(StatusCode::OK, &json!({ "status": "healthy" }))
}

async fn meta(State(site): Shared) -> Response {
    let has_traces = match &site.dashboard {
        Some(dashboard) => dashboard.is_available().await,
        None => false,
    };
    let body = json!({
        "ui_mode": "developer",
        "version": env!("CARGO_PKG_VERSION"),
        "framework": "agent_framework",
        "runtime": "rust",
        "capabilities": {
            "instrumentation": has_traces,
            "tracing": has_traces,
            "trace_retrieval": has_traces,
            "openai_proxy": false,
            "deployment": false,
        },
        "auth_required": site.access.token().is_some(),
    });
    web::json(StatusCode::OK, &body)
}

async fn listed(backend: &Backend) -> Vec<Value> {
    if !backend.entities.is_empty() {
        return backend.named();
    }
    let read = async {
        let mut request = TransportRequest::new(Method::GET, "v1/entities", "");
        add_token(&mut request.headers, backend);
        let answer = backend.transport.send(request).await.ok()?;
        if !answer.status.is_success() {
            return None;
        }
        let body = answer.body.read(LARGEST_LIST).await.ok()?;
        serde_json::from_slice::<Value>(&body).ok()
    };
    let answer = timeout(LIST_TIME, read).await.ok().flatten();
    if answer.is_none() {
        // The other servers still work.
        tracing::warn!(backend = backend.name, "a server gave no list of entities");
    }
    answer.map_or_default(|answer| backend.listed(answer))
}

async fn entities(State(site): Shared) -> Response {
    let backends = site.backends();
    let all = join_all(backends.iter().map(|backend| listed(backend))).await;
    let all: Vec<Value> = all.into_iter().flatten().collect();
    web::json(StatusCode::OK, &json!({ "entities": all }))
}

fn wrong_target() -> Refusal {
    Refusal::detail(StatusCode::BAD_REQUEST, "Invalid proxy target.")
}

fn with_question(path: String, question: Option<&str>) -> String {
    match question {
        Some(question) if !question.is_empty() => format!("{path}?{question}"),
        _ => path,
    }
}

/// The part of the path after the name of the route, as the caller wrote it.
fn rest<'a>(request: &'a Request, route: &str) -> &'a str {
    let path = request.uri().path();
    let rest = path.strip_prefix(route).unwrap_or_default();
    rest.strip_prefix('/').unwrap_or(rest)
}

async fn entity(State(site): Shared, request: Request) -> Answer<Response> {
    let path = rest(&request, "/v1/entities");
    let found = find_path(&site.backends(), path);
    let (backend, rest) = found.ok_or_else(|| Refusal::missing("Entity not found"))?;
    let path = safe_path("v1/entities", &rest).ok_or_else(wrong_target)?;
    let path = with_question(path, request.uri().query());
    let (parts, body) = request.into_parts();
    let body = read_body(&parts, body, &site.limits).await?;
    let request = Forward {
        method: parts.method,
        path,
        headers: &parts.headers,
        body: body.into(),
        trace: None,
    };
    forward(&site, &backend, request).await
}

fn no_backend() -> Refusal {
    Refusal::detail(StatusCode::BAD_GATEWAY, "There is no agent server")
}

fn first(site: &Site) -> Answer<Arc<Backend>> {
    site.backends().into_iter().next().ok_or_else(no_backend)
}

/// The id with the name of its server, and the server.
fn named(site: &Site, body: &Value, field: &str) -> Option<(Arc<Backend>, String)> {
    let id = body.at("metadata").at(field).as_str()?;
    find(&site.backends(), id)
}

async fn responses(State(site): Shared, request: Request) -> Answer<Response> {
    let (parts, body) = request.into_parts();
    let mut body = web::read_json::<Value>(&parts, body, &site.limits).await?;
    let entity_id = body.at("metadata").at("entity_id").as_str();
    let entity_id = entity_id.map(str::to_owned);
    let mut trace = None;
    let backend = match entity_id {
        None => first(&site)?,
        Some(entity_id) => {
            let found = find(&site.backends(), &entity_id);
            let (backend, id) = found.ok_or_else(|| {
                Refusal::missing(&format!("No backend found for entity '{entity_id}'"))
            })?;
            if let Some(metadata) = body.get_mut("metadata") {
                metadata.set("entity_id", id.into());
            }
            trace = site.dashboard.is_some().then(|| Trace {
                trace_id: uuid::Uuid::new_v4().simple().to_string(),
                entity_id,
            });
            backend
        }
    };
    let request = Forward {
        method: parts.method,
        path: "v1/responses".to_owned(),
        headers: &parts.headers,
        body: Bytes::from(body.to_string()),
        trace,
    };
    forward(&site, &backend, request).await
}

/// Reads or stops a response that went through this server.
async fn response(State(site): Shared, request: Request) -> Answer<Response> {
    let rest = rest(&request, "/v1/responses");
    let id = rest.split('/').next().unwrap_or_default();
    let backend = site.responses.get(id);
    let backend = backend.ok_or_else(|| Refusal::missing(&format!("Response {id} not found")))?;
    let path = safe_path("v1/responses", rest).ok_or_else(wrong_target)?;
    let request = Forward {
        method: request.method().clone(),
        path: with_question(path, request.uri().query()),
        headers: request.headers(),
        body: Bytes::new(),
        trace: None,
    };
    forward(&site, &backend, request).await
}

async fn traces(State(site): Shared, Path(id): Path<String>) -> Answer<Response> {
    let trace = site.traces.get(&id);
    let trace = trace.ok_or_else(|| Refusal::missing(&format!("Response {id} not found")))?;
    let unavailable = || {
        let text = "The dashboard with the traces does not answer";
        Refusal::detail(StatusCode::SERVICE_UNAVAILABLE, text)
    };
    let dashboard = site.dashboard.as_ref().ok_or_else(unavailable)?;
    let events = dashboard.events(&trace.trace_id, &id, &trace.entity_id);
    let events = events.await.ok_or_else(unavailable)?;
    // The screen asks again as long as the dashboard has nothing.
    let status = if events.is_empty() {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok(web::json(status, &json!({ "data": events })))
}

/// The names under which a caller says to whom a conversation belongs.
const OWNERS: [&str; 2] = ["agent_id", "entity_id"];

async fn conversations(State(site): Shared, request: Request) -> Answer<Response> {
    let backends = site.backends();
    let path = rest(&request, "/v1/conversations").to_owned();
    let conversation = path.split('/').next().unwrap_or_default().to_owned();
    let mut question = request.uri().query().unwrap_or_default().to_owned();
    let mut backend = None;
    for name in OWNERS {
        let id = query(request.uri(), name).unwrap_or_default();
        if let Some((found, id)) = find(&backends, &id) {
            question = with_query(&question, name, &id);
            backend = Some(found);
        }
    }
    let backend = backend.or_else(|| site.conversations.get(&conversation));

    let (parts, body) = request.into_parts();
    let mut body = read_body(&parts, body, &site.limits).await?;
    let mut json: Value = serde_json::from_slice(&body).unwrap_or_default();
    let mut by_body = None;
    for name in OWNERS {
        if let Some((found, id)) = named(&site, &json, name) {
            if let Some(metadata) = json.get_mut("metadata") {
                metadata.set(name, id.into());
            }
            by_body = Some(found);
        }
    }
    if by_body.is_some() {
        body = json.to_string().into_bytes();
    }
    let known = backend.or(by_body);
    let backend = match &known {
        Some(backend) => Arc::clone(backend),
        None => first(&site)?,
    };
    let target = safe_path("v1/conversations", &path).ok_or_else(wrong_target)?;
    let is_new = conversation.is_empty() && parts.method == Method::POST;
    let request = Forward {
        method: parts.method,
        path: with_question(target, Some(&question)),
        headers: &parts.headers,
        body: body.into(),
        trace: None,
    };
    let answer = forward(&site, &backend, request).await?;
    if known.is_none() || !answer.status().is_success() {
        return Ok(answer);
    }
    if is_new {
        return remember(&site, &backend, answer).await;
    }
    if !conversation.is_empty() {
        site.conversations.set(&conversation, backend);
    }
    Ok(answer)
}

/// Reads the id of a new conversation, so later requests go to the same server.
async fn remember(site: &Site, backend: &Arc<Backend>, answer: Response) -> Answer<Response> {
    let (parts, body) = answer.into_parts();
    let body = axum::body::to_bytes(body, LARGEST_LIST)
        .await
        .map_err(|_| {
            let text = format!("The answer of the server '{}' broke off", backend.name);
            Refusal::detail(StatusCode::BAD_GATEWAY, text)
        })?;
    let json: Value = serde_json::from_slice(&body).unwrap_or_default();
    if let Some(id) = json.at("id").as_str() {
        site.conversations.set(id, Arc::clone(backend));
    }
    Ok(Response::from_parts(parts, body.into()))
}
