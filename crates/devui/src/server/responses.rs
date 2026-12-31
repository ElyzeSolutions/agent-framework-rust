//! The route that runs an agent or a workflow.

use agent_framework_hosting::web::{self, events};
use agent_framework_hosting::{Work, sse};
use axum::extract::{Path, Request, State};
use axum::response::Response;
use futures_util::{Stream, StreamExt as _, stream};
use http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use serde_json::{Value, json};

use super::body::{json as read_json, query};
use super::proxied::{self, wants_proxy};
use super::{Shared, Site};
use crate::json::Json as _;
use crate::refusal::{Answer, Refusal};
use crate::run::{Replay, RunOrder};

/// The stream of events with the headers that the screen knows.
pub(super) fn stream_answer<S>(site: &Site, frames: S, response_id: Option<&str>) -> Response
where
    S: Stream<Item = String> + Send + 'static,
{
    let mut answer = events(frames, site.limits.silence);
    let headers = answer.headers_mut();
    let cache = HeaderValue::from_static("no-cache");
    headers.insert(header::CACHE_CONTROL, cache);
    if let Some(id) = response_id.and_then(|id| HeaderValue::from_str(id).ok()) {
        headers.insert("x-response-id", id);
    }
    answer
}

/// One event as a line, and the word at the end.
fn frames(work: Work<Value>) -> impl Stream<Item = String> + Send {
    let frames = work.map(|event| {
        let event = event.unwrap_or_else(|_| {
            tracing::error!("a run broke off");
            broken_off()
        });
        sse::data(&event).unwrap_or_else(|_| ": an event has no JSON form\n\n".to_owned())
    });
    frames.chain(stream::iter([sse::DONE.to_owned()]))
}

fn broken_off() -> Value {
    let error = json!({ "message": "The run broke off", "code": "server_error" });
    json!({ "type": "response.failed", "response": { "status": "failed", "output": [], "error": error } })
}

pub(super) async fn create(
    State(site): Shared,
    headers: HeaderMap,
    request: Request,
) -> Answer<Response> {
    let body = read_json(request, &site.limits).await?;
    if wants_proxy(&headers) {
        return proxied::run(&site, body).await;
    }
    let order = RunOrder::from_json(body)?;
    // The body holds the words of a person, so the log has only the name.
    tracing::info!(
        entity_id = order.entity_id.as_deref().unwrap_or("none"),
        "Extracted entity_id"
    );
    let is_stream = order.stream;
    let running = site.runner.start(order)?;
    if is_stream {
        let id = running.response_id;
        return Ok(stream_answer(&site, frames(running.events), Some(&id)));
    }
    let mut events = running.events;
    let mut last = Value::Null;
    while let Some(event) = events.next().await {
        last = event.unwrap_or_else(|_| broken_off());
    }
    let response = last.at("response");
    if response.is_null() {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        return Err(Refusal::error(
            status,
            "Request execution failed",
            "invalid_request_error",
            None,
        ));
    }
    Ok(web::json(StatusCode::OK, response))
}

pub(super) async fn cancel(State(site): Shared, Path(id): Path<String>) -> Response {
    let status = site.runner.active.cancel(&id).await.as_str();
    web::json(
        StatusCode::OK,
        &json!({ "status": status, "response_id": id }),
    )
}

/// Reads a response again after a lost connection. The number is the one of the last event that the caller has.
pub(super) async fn read(
    State(site): Shared,
    Path(id): Path<String>,
    uri: Uri,
) -> Answer<Response> {
    let after = query(&uri, "starting_after").and_then(|after| after.parse().ok());
    let replay = site.runner.active.read(&id, after.unwrap_or(0));
    let replay = replay.ok_or_else(|| Refusal::missing(&format!("Response {id} not found")))?;
    if query(&uri, "stream").as_deref() == Some("true") {
        return Ok(stream_answer(&site, replayed(replay), Some(&id)));
    }
    let status = StatusCode::BAD_REQUEST;
    Err(Refusal::invalid(
        status,
        "A response can be read again only as a stream. Use stream=true.",
    ))
}

fn replayed(replay: Replay) -> impl Stream<Item = String> + Send {
    let events = stream::unfold(replay, |mut replay| async move {
        let frame = match replay.next().await {
            Ok(frame) => frame?.to_string(),
            // The oldest events went away. The reader goes on with the next one.
            Err(_) => ": some events are not here any more\n\n".to_owned(),
        };
        Some((frame, replay))
    });
    events.chain(stream::iter([sse::DONE.to_owned()]))
}
