//! The route of the Chat Completions API.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::web::{OwnerRule, WebLimits, events, json, read_json};
use axum::Router;
use axum::extract::{Request, State};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use futures_util::StreamExt as _;
use http::StatusCode;

use super::{ChatCompletionsReply, ChatCompletionsServer, CompletionEvent};

struct Site {
    server: ChatCompletionsServer,
    owner: OwnerRule,
    limits: WebLimits,
}

impl ChatCompletionsServer {
    /// The route `/chat/completions`.
    ///
    /// A client of OpenAI wants it below its base address, so use `Router::new().nest("/v1", router)`. The rule finds the owner of
    /// each request.
    pub fn router(&self, owner: OwnerRule, limits: WebLimits) -> Router {
        let site = Site {
            server: self.clone(),
            owner,
            limits,
        };
        Router::new()
            .route("/chat/completions", post(create))
            .with_state(Arc::new(site))
    }
}

async fn create(State(site): State<Arc<Site>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let reply = async {
        let owner = site.owner.owner(&parts)?;
        let body: JsonMap = read_json(&parts, body, &site.limits).await?;
        site.server.create(&owner, &body).await
    };
    match reply.await {
        Ok(ChatCompletionsReply::Done(body)) => json(StatusCode::OK, &body),
        Ok(ChatCompletionsReply::Events(all)) => events(
            all.map(|event: CompletionEvent| event.to_sse()),
            site.limits.silence,
        ),
        Err(error) => error.into_response(),
    }
}
