//! The route of a webhook.

use agent_framework_hosting::web::{WebLimits, read_body};
use agent_framework_hosting::{HostError, HostResult};
use axum::Router;
use axum::extract::{Request, State};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use http::{HeaderMap, HeaderValue, StatusCode};

use super::{SECRET_HEADER, TelegramServer};

impl TelegramServer {
    /// The route of the webhook at `/`. Put it where you want: `Router::new().nest("/telegram", server.router())`.
    pub fn router(&self) -> Router {
        Router::new()
            .route("/", post(take))
            .with_state(self.clone())
    }
}

fn secret_of(headers: &HeaderMap) -> Option<&[u8]> {
    headers.get(SECRET_HEADER).map(HeaderValue::as_bytes)
}

async fn take(State(server): State<TelegramServer>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let taken = async {
        let secret = secret_of(&parts.headers);
        server.check_secret(secret)?;
        let limits = WebLimits {
            body: server.0.limits.body,
            ..WebLimits::default()
        };
        let body = read_body(&parts, body, &limits).await?;
        server.receive(secret, &body).await
    };
    let taken: HostResult<()> = taken.await;
    taken.map_or_else(HostError::into_response, |()| {
        StatusCode::OK.into_response()
    })
}
