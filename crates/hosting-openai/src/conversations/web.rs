//! The routes of the Conversations API.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::web::{OwnerRule, WebLimits, json, read_json};
use agent_framework_hosting::{HostResult, Owner};
use axum::Router;
use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{get, post};
use http::StatusCode;
use serde_json::Value;

use super::ConversationsServer;
use crate::page::Page;
use crate::web::query;

struct Site {
    server: ConversationsServer,
    owner: OwnerRule,
    limits: WebLimits,
}

type Shared = State<Arc<Site>>;

impl ConversationsServer {
    /// The routes `/conversations`, `/conversations/{id}`, `/conversations/{id}/items` and `/conversations/{id}/items/{item_id}`.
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
            .route("/conversations", post(create).get(of_agent))
            .route(
                "/conversations/{id}",
                get(read).post(update).patch(update).delete(delete),
            )
            .route("/conversations/{id}/items", get(items).post(add_items))
            .route(
                "/conversations/{id}/items/{item_id}",
                get(item).delete(delete_item),
            )
            .with_state(Arc::new(site))
    }
}

fn answer(result: HostResult<Value>) -> Response {
    match result {
        Ok(body) => json(StatusCode::OK, &body),
        Err(error) => error.into_response(),
    }
}

impl Site {
    /// The owner and the body.
    async fn read(&self, request: Request) -> HostResult<(Owner, JsonMap)> {
        let (parts, body) = request.into_parts();
        let owner = self.owner.owner(&parts)?;
        let body = read_json(&parts, body, &self.limits).await?;
        Ok((owner, body))
    }
}

async fn create(State(site): Shared, request: Request) -> Response {
    let done = async {
        let (owner, body) = site.read(request).await?;
        site.server.create(&owner, &body).await
    };
    answer(done.await)
}

async fn of_agent(State(site): Shared, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async {
        let owner = site.owner.owner(&parts)?;
        let fields = query(&parts);
        let agent = fields.iter().find(|(key, _)| key == "agent_id");
        let agent = agent.map(|(_, agent)| agent.as_str());
        site.server.of_agent(&owner, agent).await
    };
    answer(done.await)
}

async fn read(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async { site.server.get(&site.owner.owner(&parts)?, &id).await };
    answer(done.await)
}

async fn update(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let done = async {
        let (owner, body) = site.read(request).await?;
        site.server.update(&owner, &id, &body).await
    };
    answer(done.await)
}

async fn delete(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async { site.server.delete(&site.owner.owner(&parts)?, &id).await };
    answer(done.await)
}

async fn items(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async {
        let owner = site.owner.owner(&parts)?;
        let page = Page::read(&query(&parts))?;
        site.server.items(&owner, &id, &page).await
    };
    answer(done.await)
}

async fn add_items(State(site): Shared, Path(id): Path<String>, request: Request) -> Response {
    let done = async {
        let (owner, body) = site.read(request).await?;
        site.server.add_items(&owner, &id, &body).await
    };
    answer(done.await)
}

type Names = Path<(String, String)>;

async fn item(State(site): Shared, Path((id, item)): Names, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async {
        let owner = site.owner.owner(&parts)?;
        site.server.item(&owner, &id, &item).await
    };
    answer(done.await)
}

async fn delete_item(State(site): Shared, Path((id, item)): Names, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let done = async {
        let owner = site.owner.owner(&parts)?;
        site.server.delete_item(&owner, &id, &item).await
    };
    answer(done.await)
}
