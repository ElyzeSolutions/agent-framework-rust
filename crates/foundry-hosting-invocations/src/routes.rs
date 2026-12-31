//! The routes.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Delivery;
use agent_framework_core::types::Error;
use agent_framework_foundry_hosting::{
    ErrorSource, InvalidHostedRequest, ParsedAgentRequest, error_response, headers, log_failure,
    request_context,
};
use agent_framework_hosting::sse;
use agent_framework_hosting::web::{events, json, read_body};
use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::{get, post};
use futures_util::{Stream, StreamExt as _, stream};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use serde_json::json;

use crate::failure::Failure;
use crate::host::{Host, is_background};
use crate::request::{InvocationRequest, new_id, place, plain_id};
use crate::turn::{End, Item, Turn};

const INVOCATION_ID: HeaderName = HeaderName::from_static("x-agent-invocation-id");
const SESSION_ID: HeaderName = HeaderName::from_static(headers::SESSION_ID);

pub(crate) fn routes(host: Arc<Host>) -> Router {
    let missing = |text: &'static str| get(move || async move { not_found(text) });
    Router::new()
        .route("/invocations", post(invoke))
        // Each turn ends with its answer, so there is nothing to read or to stop later.
        .route(
            "/invocations/{id}",
            get(|| async { not_found("get_invocation not implemented") }),
        )
        .route(
            "/invocations/{id}/cancel",
            post(|| async { not_found("cancel_invocation not implemented") }),
        )
        .route("/invocations/docs/openapi.json", get(openapi))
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

async fn openapi(State(host): State<Arc<Host>>) -> Response {
    match &host.openapi {
        Some(description) => json(StatusCode::OK, description),
        None => not_found("No OpenAPI spec registered"),
    }
}

/// Every answer names the call, and the session as soon as the host knows it.
async fn invoke(State(host): State<Arc<Host>>, request: Request) -> Response {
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

async fn answer(
    host: Arc<Host>,
    request: Request,
    id: &Arc<str>,
    session: &mut Option<Arc<str>>,
) -> Result<Response, Failure> {
    let (parts, body) = request.into_parts();
    let mut context = request_context(&parts)?;
    let place = place(&host.config.now(), &parts.uri, &mut context).inspect_err(Failure::log)?;
    *session = Some(Arc::clone(&place.session));
    let body = read_body(&parts, body, &host.limits).await?;
    let request = Arc::new(InvocationRequest {
        context,
        invocation_id: Arc::clone(id),
        headers: parts.headers,
        uri: parts.uri,
        body,
    });
    let input = read(&host, &request).await?;
    // The slot is free again when the turn ends, or when nobody reads the answer.
    let guard = host
        .turns
        .start_now(&place.id)
        .ok_or_else(Failure::locked)?;
    let is_stream = input.stream.unwrap_or(false);
    let delivery = if is_stream {
        Delivery::Streamed
    } else {
        Delivery::Whole
    };
    let id = Arc::clone(&place.session);
    // Without a time the caller gets no comments.
    let silence = host.config.now().silence.unwrap_or(Duration::MAX);
    let turn = Turn {
        host,
        request,
        place,
        input,
        delivery,
        guard,
    };
    if is_stream {
        return Ok(events(frames(turn, id), silence));
    }
    let End { text, frames } = whole(turn).await?;
    // Only a turn that waits for the caller has requests.
    let body = if frames.is_empty() {
        json!({"response": text})
    } else {
        json!({"response": text, "requests": frames})
    };
    Ok(json(StatusCode::OK, &body))
}

async fn read(
    host: &Host,
    request: &Arc<InvocationRequest>,
) -> Result<ParsedAgentRequest, Failure> {
    let input = host.read(request).await.map_err(|error| {
        Failure::of_refusal(&error).unwrap_or_else(|| {
            log_failure(&host.telemetry, "Invocations input parser failed", &error);
            Failure::preparation()
        })
    })?;
    if input.background == Some(true) {
        let text = "Invocations agent hosting does not support background execution.";
        return Err(Failure::from(&InvalidHostedRequest::new(text)));
    }
    if is_background(&input.options.extra) {
        // The provider would start work that this host never reads.
        let failure = Failure::setup(
            "Provider background cannot be enabled: Invocations agent hosting does not support background execution; remove \
             `background: true` from the parse_input options.",
            ErrorSource::User,
        );
        failure.log();
        return Err(failure);
    }
    Ok(input)
}

async fn whole(turn: Turn) -> Result<End, Failure> {
    let host = Arc::clone(&turn.host);
    let mut work = turn.start();
    while let Some(item) = work.next().await {
        match item {
            Ok(Item::Delta(_)) => {}
            Ok(Item::End(end)) => return end,
            Err(error) => return Err(broken(&host, &error)),
        }
    }
    Err(Failure::invocation())
}

/// The work itself broke, for example in a function of the program that makes an agent.
fn broken(host: &Host, error: &Error) -> Failure {
    log_failure(&host.telemetry, "Invocations agent failed", error);
    Failure::invocation()
}

/// The events of a turn. Nothing starts before the first read.
fn frames(turn: Turn, session: Arc<str>) -> impl Stream<Item = String> + Send + 'static {
    let span = tracing::Span::current();
    let host = Arc::clone(&turn.host);
    let work = stream::once(async move { span.in_scope(|| turn.start()) }).flatten();
    work.flat_map(move |item| {
        stream::iter(match item {
            Ok(Item::Delta(text)) => vec![event("delta", &json!({"text": text}))],
            Ok(Item::End(Ok(end))) => {
                let requests = end.frames.iter().map(|frame| event("request_info", frame));
                let done = event("done", &json!({"session_id": *session}));
                requests.chain([done]).collect()
            }
            Ok(Item::End(Err(failure))) => vec![failure.to_event()],
            Err(error) => vec![broken(&host, &error).to_event()],
        })
    })
}

fn event(name: &str, data: &serde_json::Value) -> String {
    // A JSON value always has a text.
    sse::event(name, data).unwrap_or_default()
}
