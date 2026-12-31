//! What goes around each request: the login, the headers, and the way to one part of a project.

use std::sync::Arc;

use agent_framework_core::telemetry::UserAgent;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::HeaderMap;
use http::header::USER_AGENT;

/// Says in each request what the framework is and which features the process used until now.
pub(super) struct Stamped {
    pub(super) inner: Arc<dyn Transport>,
    pub(super) agent: UserAgent,
}

impl Transport for Stamped {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        // A name that the program gave stays alone.
        if !request.headers.contains_key(USER_AGENT) {
            self.agent.add_to(&mut request.headers);
        }
        self.agent.stamp(&mut request.headers);
        self.inner.send(request)
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

/// The way to one part of a project, for a client that knows only the paths of that part.
pub(crate) struct Route {
    pub(crate) project: Arc<dyn Transport>,
    /// Goes before each path, with a slash at the end.
    pub(crate) folder: String,
    /// Goes after each path, for example `api-version=v1`.
    pub(crate) query: Option<&'static str>,
    pub(crate) headers: HeaderMap,
}

impl Transport for Route {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        request.path.insert_str(0, &self.folder);
        if let Some(query) = self.query {
            let mark = if request.path.contains('?') { '&' } else { '?' };
            request.path.push(mark);
            request.path.push_str(query);
        }
        if !self.headers.is_empty() {
            let mut headers = self.headers.clone();
            headers.extend(std::mem::take(&mut request.headers));
            request.headers = headers;
        }
        self.project.send(request)
    }

    fn server_address(&self) -> Option<&str> {
        self.project.server_address()
    }
}
