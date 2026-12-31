//! The routes of the conversations, as the service of `OpenAI` has them.

use agent_framework_core::telemetry::error_name;
use agent_framework_core::types::{Error, JsonMap};
use agent_framework_hosting::web;
use agent_framework_workflows::CheckpointStorage as _;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::{HeaderMap, StatusCode, Uri};
use serde_json::{Value, json};

use super::body::{object, query};
use super::proxied::wants_proxy;
use super::{Shared, Site};
use crate::conversation::{Conversation, Order};
use crate::refusal::{Answer, Refusal};

fn found(body: &Value) -> Response {
    web::json(StatusCode::OK, body)
}

fn missing() -> Refusal {
    Refusal::missing("Conversation not found")
}

fn broken(error: &Error) -> Refusal {
    tracing::error!(error = error_name(error), "a conversation cannot be read");
    Refusal::detail(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Failed to read the conversation",
    )
}

fn conversation(site: &Site, id: &str) -> Answer<Conversation> {
    site.runner.conversations.get(id).ok_or_else(missing)
}

fn metadata(mut body: JsonMap) -> JsonMap {
    match body.remove("metadata") {
        Some(Value::Object(metadata)) => metadata,
        _ => JsonMap::new(),
    }
}

pub(super) async fn create(
    State(site): Shared,
    headers: HeaderMap,
    request: Request,
) -> Answer<Response> {
    let body = object(request, &site.limits).await?;
    if wants_proxy(&headers) {
        return super::proxied::create_conversation(&site, &body).await;
    }
    let conversation = site.runner.conversations.create(metadata(body), None);
    Ok(found(&conversation.to_json()))
}

pub(super) async fn list(State(site): Shared, uri: Uri) -> Answer<Response> {
    let filter: Vec<(&str, String)> = ["agent_id", "entity_id", "type"]
        .into_iter()
        .filter_map(|name| Some((name, query(&uri, name).filter(|value| !value.is_empty())?)))
        .collect();
    let filter: Vec<(&str, &str)> = filter
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let rows = site.runner.conversations.list(&filter);
    Ok(found(
        &json!({ "object": "list", "data": rows, "has_more": false }),
    ))
}

pub(super) async fn get(State(site): Shared, Path(id): Path<String>) -> Answer<Response> {
    Ok(found(&conversation(&site, &id)?.to_json()))
}

pub(super) async fn update(
    State(site): Shared,
    Path(id): Path<String>,
    request: Request,
) -> Answer<Response> {
    let body = object(request, &site.limits).await?;
    let conversation = site.runner.conversations.update(&id, metadata(body))?;
    Ok(found(&conversation.to_json()))
}

pub(super) async fn delete(State(site): Shared, Path(id): Path<String>) -> Answer<Response> {
    Ok(found(&site.runner.delete_conversation(&id)?))
}

pub(super) async fn add_items(
    State(site): Shared,
    Path(id): Path<String>,
    request: Request,
) -> Answer<Response> {
    let mut body = object(request, &site.limits).await?;
    let items = match body.remove("items") {
        Some(Value::Array(items)) => items,
        None => Vec::new(),
        Some(_) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return Err(Refusal::detail(status, "'items' must be a list"));
        }
    };
    let items = site.runner.conversations.add_items(&id, &items).await?;
    Ok(found(&json!({ "object": "list", "data": items })))
}

pub(super) async fn items(
    State(site): Shared,
    Path(id): Path<String>,
    uri: Uri,
) -> Answer<Response> {
    let conversation = site.runner.conversations.get(&id);
    let conversation =
        conversation.ok_or_else(|| Refusal::missing(&format!("Conversation {id} not found")))?;
    let limit = match query(&uri, "limit") {
        None => 100,
        Some(limit) => limit.parse::<usize>().map_err(|_| {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            Refusal::detail(status, "'limit' must be a whole number")
        })?,
    };
    let order = match query(&uri, "order").as_deref() {
        Some("desc") => Order::Descending,
        _ => Order::Ascending,
    };
    let after = query(&uri, "after");
    let page = conversation.items(limit, after.as_deref(), order).await;
    let page = page.map_err(|error| broken(&error))?;
    Ok(found(&json!({
        "object": "list",
        "data": page.items,
        "has_more": page.has_more,
        "metadata": { "traces": conversation.traces() },
    })))
}

pub(super) async fn item(
    State(site): Shared,
    Path((id, item)): Path<(String, String)>,
) -> Answer<Response> {
    let nothing = || Refusal::missing("Item not found");
    let conversation = site.runner.conversations.get(&id).ok_or_else(nothing)?;
    let item = conversation
        .item(&item)
        .await
        .map_err(|error| broken(&error))?;
    Ok(found(&item.ok_or_else(nothing)?))
}

pub(super) async fn delete_item(
    State(site): Shared,
    Path((id, item)): Path<(String, String)>,
) -> Answer<Response> {
    let Some(checkpoint) = item.strip_prefix("checkpoint_") else {
        let status = StatusCode::NOT_IMPLEMENTED;
        return Err(Refusal::detail(
            status,
            "Deletion of non-checkpoint items not implemented",
        ));
    };
    let nothing = || Refusal::missing("Checkpoint not found");
    let conversation = site.runner.conversations.get(&id).ok_or_else(nothing)?;
    let deleted = conversation.checkpoints().delete(checkpoint).await;
    if !deleted.map_err(|error| broken(&error))? {
        return Err(nothing());
    }
    Ok(found(
        &json!({ "id": item, "object": "item.deleted", "deleted": true }),
    ))
}
