//! The routes of the Responses API.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::web::{OwnerRule, WebLimits, events, json, read_json};
use agent_framework_hosting::{HostError, HostResult, Owner};
use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{get, post};
use futures_util::StreamExt as _;
use http::StatusCode;
use http::request::Parts;
use serde_json::Value;

use super::{ResponseEvent, ResponsesReply, ResponsesServer};
use crate::page::Page;
use crate::web::query;

struct Site {
    server: ResponsesServer,
    owner: OwnerRule,
    limits: WebLimits,
}

type Shared = State<std::sync::Arc<Site>>;

impl ResponsesServer {
    /// The routes `/responses`, `/responses/{id}`, `/responses/{id}/cancel` and `/responses/{id}/input_items`.
    ///
    /// A client of OpenAI wants them below its base address, so use `Router::new().nest("/v1", router)`. The rule finds the owner of
    /// each request.
    pub fn router(&self, owner: OwnerRule, limits: WebLimits) -> Router {
        let site = Site {
            server: self.clone(),
            owner,
            limits,
        };
        Router::new()
            .route("/responses", post(create))
            .route("/responses/{id}", get(read).delete(delete))
            .route("/responses/{id}/cancel", post(cancel))
            .route("/responses/{id}/input_items", get(input_items))
            .with_state(std::sync::Arc::new(site))
    }
}

fn answer(result: HostResult<Value>) -> Response {
    match result {
        Ok(body) => json(StatusCode::OK, &body),
        Err(error) => error.into_response(),
    }
}

async fn create(State(site): Shared, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let reply = async {
        let owner = site.owner.owner(&parts)?;
        let mut body: JsonMap = read_json(&parts, body, &site.limits).await?;
        // The address can ask for events too.
        if let Some(streams) = streams(&parts)? {
            body.insert("stream".to_owned(), Value::from(streams));
        }
        site.server.create(&owner, &body).await
    };
    match reply.await {
        Ok(ResponsesReply::Done(body)) => json(StatusCode::OK, &body),
        Ok(ResponsesReply::Accepted(body)) => json(StatusCode::ACCEPTED, &body),
        Ok(ResponsesReply::Events(all)) => events(
            all.map(|event: ResponseEvent| event.to_sse()),
            site.limits.silence,
        ),
        Err(error) => error.into_response(),
    }
}

fn find(parts: &Parts, name: &str) -> Option<String> {
    let mut fields = query(parts).into_iter();
    fields.find(|(key, _)| key == name).map(|(_, value)| value)
}

fn streams(parts: &Parts) -> HostResult<Option<bool>> {
    match find(parts, "stream").as_deref() {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(HostError::invalid("`stream` must be true or false").with_param("stream")),
    }
}

async fn read(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let again = || {
        let owner = site.owner.owner(&parts)?;
        if streams(&parts)? != Some(true) {
            return Ok(answer(site.server.get(&owner, &id)));
        }
        let after = find(&parts, "starting_after").map(|after| {
            after.parse::<u64>().map_err(|_| {
                HostError::invalid("`starting_after` must be a whole number")
                    .with_param("starting_after")
            })
        });
        let all = site.server.read_again(&owner, &id, after.transpose()?)?;
        Ok(events(all.map(|event| event.to_sse()), site.limits.silence))
    };
    again().unwrap_or_else(|error: HostError| error.into_response())
}

async fn delete(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async { site.server.delete(&site.owner.owner(&parts)?, &id).await };
    answer(done.await)
}

async fn cancel(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async { site.server.cancel(&site.owner.owner(&parts)?, &id).await };
    answer(done.await)
}

async fn input_items(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let items = |owner: Owner| {
        let page = Page::read(&query(&parts))?;
        site.server.input_items(&owner, &id, &page)
    };
    answer(site.owner.owner(&parts).and_then(items))
}
