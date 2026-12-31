//! All routes.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::middleware::from_fn;
use axum::middleware::from_fn_with_state;
use axum::response::Response;
use axum::routing::{get, post};
use http::StatusCode;

use agent_framework_hosting::web;

use super::{Shared, Site, assets, conversations, deployments, entities, responses};
use crate::access::{frame, guard};
use crate::refusal::{Answer, Refusal};

async fn health(State(site): Shared) -> Response {
    web::json(StatusCode::OK, &site.health())
}

async fn meta(State(site): Shared) -> Response {
    web::json(StatusCode::OK, &site.meta())
}

async fn unknown(request: Request) -> Refusal {
    // Safe in a log: `method` is a word such as `GET`.
    tracing::debug!(method = %request.method(), "an unknown route");
    Refusal::detail(StatusCode::NOT_FOUND, "Not Found")
}

async fn wrong_method() -> Answer<()> {
    let status = StatusCode::METHOD_NOT_ALLOWED;
    Err(Refusal::detail(status, "Method Not Allowed"))
}

/// The routes with their guard.
pub(super) fn router(site: Arc<Site>) -> Router {
    let access = Arc::clone(&site.access);
    let has_screen = site.has_screen;
    let items = "/v1/conversations/{id}/items";
    let item = "/v1/conversations/{id}/items/{item}";
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/meta", get(meta))
        .route("/v1/entities", get(entities::list))
        .route("/v1/entities/{id}/info", get(entities::info))
        .route("/v1/entities/{id}/reload", post(entities::reload))
        .route("/v1/entities/{id}/deploy", post(deployments::create_for))
        .route(
            "/v1/deployments",
            get(deployments::list).post(deployments::create),
        )
        .route(
            "/v1/deployments/{id}",
            get(deployments::get).delete(deployments::delete),
        )
        .route("/v1/responses", post(responses::create))
        .route("/v1/responses/{id}", get(responses::read))
        .route("/v1/responses/{id}/cancel", post(responses::cancel))
        .route(
            "/v1/conversations",
            get(conversations::list).post(conversations::create),
        )
        .route(
            "/v1/conversations/{id}",
            get(conversations::get)
                .post(conversations::update)
                .delete(conversations::delete),
        )
        .route(
            items,
            get(conversations::items).post(conversations::add_items),
        )
        .route(
            item,
            get(conversations::item).delete(conversations::delete_item),
        );
    if has_screen {
        router = router
            .route("/", get(assets::file))
            .fallback(get(assets::file).fallback(unknown));
    } else {
        router = router.fallback(unknown);
    }
    router
        .method_not_allowed_fallback(wrong_method)
        .layer(from_fn_with_state(access, guard))
        .layer(from_fn(frame))
        .with_state(site)
}
