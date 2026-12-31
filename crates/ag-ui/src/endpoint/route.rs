//! The endpoint as a route of `axum`.

use std::convert::Infallible;

use agent_framework_hosting::web::{WebLimits, read_body};
use axum::body::Body;
use axum::extract::Request;
use axum::response::Response;
use axum::routing::{MethodRouter, post};
use futures_util::StreamExt as _;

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
        let limits = WebLimits {
            body: self.0.max_body,
            ..WebLimits::default()
        };
        let response = match read_body(&parts, body, &limits).await {
            Ok(body) => self.handle(Request::from_parts(parts, body.into())).await,
            Err(error) => Refusal::new(error.status, error.message).into_response(),
        };
        response.map(|frames| Body::from_stream(frames.map(Ok::<_, Infallible>)))
    }
}
