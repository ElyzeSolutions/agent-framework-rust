//! The endpoint as a route of `axum`.

use std::convert::Infallible;

use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use axum::routing::{MethodRouter, post};
use bytes::{Bytes, BytesMut};
use futures_util::StreamExt as _;
use http::StatusCode;

use super::request::too_large;
use super::{Endpoint, Refusal};

impl Endpoint {
    /// A route that takes `POST` requests.
    ///
    /// ```
    /// use agent_framework_ag_ui::Endpoint;
    ///
    /// fn app(endpoint: &Endpoint) -> axum::Router {
    ///     axum::Router::new().route("/agent", endpoint.route())
    /// }
    /// ```
    ///
    /// Layers of the router run before it, for example the check of a sign-in. The limit for the size of a body is the one of
    /// the [builder](super::EndpointBuilder::max_body), not the one of `axum`.
    pub fn route<S: Clone + Send + Sync + 'static>(&self) -> MethodRouter<S> {
        let endpoint = self.clone();
        post(move |request: Request| {
            let endpoint = endpoint.clone();
            async move { endpoint.answer(request).await }
        })
    }

    async fn answer(&self, request: Request) -> Response {
        let (parts, body) = request.into_parts();
        let response = match read(body, self.0.max_body).await {
            Ok(body) => self.handle(Request::from_parts(parts, body)).await,
            Err(refusal) => refusal.into_response(),
        };
        response.map(|frames| Body::from_stream(frames.map(Ok::<_, Infallible>)))
    }
}

async fn read(body: Body, max: usize) -> Result<Bytes, Refusal> {
    let mut parts = body.into_data_stream();
    let mut whole = BytesMut::new();
    while let Some(part) = parts.next().await {
        let part = part.map_err(|_| {
            let text = "The body did not arrive completely.";
            Refusal::new(StatusCode::BAD_REQUEST, text)
        })?;
        if part.len() > max - whole.len() {
            return Err(too_large());
        }
        whole.extend_from_slice(&part);
    }
    Ok(whole.freeze())
}
