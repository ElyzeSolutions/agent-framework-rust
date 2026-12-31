//! The routes that put an entity into the cloud. Only a developer has them.

use std::path::PathBuf;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::{sse, web};
use axum::extract::{Path, Request, State};
use axum::response::Response;
use futures_util::StreamExt as _;
use http::{StatusCode, Uri};
use serde_json::json;

use super::body::{object, query};
use super::responses::stream_answer;
use super::{Shared, Site};
use crate::deploy::DeploymentConfig;
use crate::refusal::{Answer, Refusal};

fn missing(id: &str) -> Refusal {
    Refusal::missing(&format!("Deployment {id} not found"))
}

/// The folder of the entity. The name comes from the list of the server and never from the request.
fn folder(site: &Site, id: &str) -> Answer<PathBuf> {
    let registry = &site.runner.registry;
    let info = registry.find(id);
    let info = info.ok_or_else(|| Refusal::missing(&format!("Entity {id} not found")))?;
    let folder = registry
        .path(&info.id)
        .filter(|_| info.deployment_supported);
    folder.ok_or_else(|| {
        let otherwise = "Deployment not supported for this entity";
        let reason = info.deployment_reason;
        let reason = reason.unwrap_or_else(|| otherwise.to_owned());
        Refusal::detail(StatusCode::BAD_REQUEST, reason)
    })
}

fn start(site: &Site, body: &JsonMap, id: Option<&str>) -> Answer<Response> {
    let wrong = |error: agent_framework_core::types::Error| {
        Refusal::detail(StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
    };
    let mut config = DeploymentConfig::from_json(body, id).map_err(wrong)?;
    let folder = folder(site, &config.entity_id)?;
    let registry = &site.runner.registry;
    config.variables = registry.variables(&config.entity_id);
    config.settings = registry.settings();
    let work = site.deployments.deploy(config, &folder).map_err(wrong)?;
    let events = work.map(|event| {
        let event = event.unwrap_or_else(|_| {
            let text = "Deployment failed: it broke off";
            json!({ "type": "deploy.failed", "message": text })
        });
        sse::data(&event).unwrap_or_else(|_| ": an event has no JSON form\n\n".to_owned())
    });
    Ok(stream_answer(site, events, None))
}

pub(super) async fn create(State(site): Shared, request: Request) -> Answer<Response> {
    site.developer("deployment")?;
    let body = object(request, &site.limits).await?;
    start(&site, &body, None)
}

/// The same for the entity in the address.
pub(super) async fn create_for(
    State(site): Shared,
    Path(id): Path<String>,
    request: Request,
) -> Answer<Response> {
    site.developer("deployment")?;
    let body = object(request, &site.limits).await?;
    start(&site, &body, Some(&id))
}

pub(super) async fn list(State(site): Shared, uri: Uri) -> Answer<Response> {
    site.developer("deployment listing")?;
    let entity = query(&uri, "entity_id").filter(|id| !id.is_empty());
    let rows = site.deployments.list(entity.as_deref());
    Ok(web::json(StatusCode::OK, &json!(rows)))
}

pub(super) async fn get(State(site): Shared, Path(id): Path<String>) -> Answer<Response> {
    site.developer("deployment details")?;
    let row = site.deployments.get(&id).ok_or_else(|| missing(&id))?;
    Ok(web::json(StatusCode::OK, &json!(row)))
}

pub(super) async fn delete(State(site): Shared, Path(id): Path<String>) -> Answer<Response> {
    site.developer("deployment deletion")?;
    if site.deployments.get(&id).is_none() {
        return Err(missing(&id));
    }
    let deleted = site.deployments.delete(&id).await;
    deleted.map_err(|error| Refusal::detail(StatusCode::BAD_GATEWAY, error.to_string()))?;
    let message = format!("Deployment {id} deleted successfully");
    let body = json!({ "success": true, "message": message });
    Ok(web::json(StatusCode::OK, &body))
}
