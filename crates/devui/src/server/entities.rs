//! The list of the agents and workflows.

use agent_framework_core::telemetry::error_name;
use agent_framework_core::types::{Error, ErrorKind};
use axum::extract::{Path, State};
use axum::response::Response;
use http::{StatusCode, Uri};
use serde_json::{Value, json};

use agent_framework_hosting::web;

use super::body::query;
use super::{Shared, Site};
use crate::entity::EntitySource;
use crate::refusal::{Answer, Refusal, shown};
use crate::server::Mode;

fn answer(body: &impl serde::Serialize) -> Answer<Response> {
    let body = serde_json::to_value(body).map_err(|_| {
        let status = StatusCode::INTERNAL_SERVER_ERROR;
        Refusal::detail(status, "The answer has no JSON form")
    })?;
    Ok(web::json(StatusCode::OK, &body))
}

pub(super) async fn list(State(site): Shared) -> Answer<Response> {
    answer(&json!({ "entities": site.runner.registry.list() }))
}

fn not_loaded(site: &Site, id: &str, error: &Error) -> Refusal {
    tracing::error!(
        entity_id = id,
        error = error_name(error),
        "an entity cannot be loaded"
    );
    let status = match error.kind() {
        ErrorKind::SettingNotFound if site.runner.registry.find(id).is_none() => {
            StatusCode::NOT_FOUND
        }
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    Refusal::detail(
        status,
        shown(error, "Entity loading", site.mode == Mode::Developer),
    )
}

/// All facts about one entity. The first call loads it.
pub(super) async fn info(
    State(site): Shared,
    Path(id): Path<String>,
    uri: Uri,
) -> Answer<Response> {
    let registry = &site.runner.registry;
    let wanted = query(&uri, "type");
    let info = registry.find(&id);
    let info = info.filter(|info| {
        let kind = info.kind.as_str();
        // A folder with an agent and a workflow has no kind before it is loaded.
        kind == "unknown"
            || wanted
                .as_deref()
                .is_none_or(|wanted| wanted.eq_ignore_ascii_case(kind))
    });
    let info = info.ok_or_else(|| Refusal::missing(&format!("Entity {id} not found")))?;
    let entity = registry.load(&info.id).await;
    let entity = entity.map_err(|error| not_loaded(&site, &info.id, &error))?;
    // Loading gives more facts.
    let mut info = registry.find(&info.id).unwrap_or(info);
    entity.add_details(&mut info);
    answer(&info)
}

pub(super) async fn reload(State(site): Shared, Path(id): Path<String>) -> Answer<Response> {
    site.developer("entity hot reload")?;
    let registry = &site.runner.registry;
    let info = registry.find(&id);
    let info = info.ok_or_else(|| Refusal::missing(&format!("Entity {id} not found")))?;
    if info.source == EntitySource::InMemory {
        return Err(Refusal::detail(
            StatusCode::BAD_REQUEST,
            "In-memory entities cannot be reloaded. They only exist in memory and have no source files to reload from.",
        ));
    }
    registry.invalidate(&info.id);
    let message = format!(
        "Entity '{}' cache cleared. Will reload on next access.",
        info.id
    );
    let body: Value = json!({ "success": true, "message": message });
    answer(&body)
}
