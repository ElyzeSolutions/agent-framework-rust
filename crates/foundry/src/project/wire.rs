//! What goes around each request: the login, the headers, and the way to one part of a project.

use std::sync::Arc;

use agent_framework_core::telemetry::UserAgent;
use agent_framework_openai::client::TokenCredential;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::header::{AUTHORIZATION, USER_AGENT};
use http::{HeaderMap, HeaderValue};

/// Adds the login and the headers of a project.
pub(super) struct Wire {
    pub(super) inner: Arc<dyn Transport>,
    pub(super) headers: HeaderMap,
    pub(super) credential: Arc<dyn TokenCredential>,
    pub(super) scope: &'static str,
    /// The `User-Agent` when nobody gave one, and the token of the used features.
    pub(super) agent: UserAgent,
}

impl Wire {
    async fn login(&self) -> Result<HeaderValue, TransportError> {
        let failed = |text: &str| TransportError::new(TransportErrorKind::Credential, text);
        let token = self.credential.token(self.scope).await;
        let token = token.map_err(|error| failed("there is no access token").with_source(error))?;
        let value = HeaderValue::from_str(&format!("Bearer {token}"));
        let mut value =
            value.map_err(|_| failed("the token has a letter that a header cannot have"))?;
        value.set_sensitive(true);
        Ok(value)
    }
}

impl Transport for Wire {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let mut headers = self.headers.clone();
            headers.extend(std::mem::take(&mut request.headers));
            if !headers.contains_key(USER_AGENT) {
                self.agent.add_to(&mut headers);
            }
            self.agent.stamp(&mut headers);
            if !headers.contains_key(AUTHORIZATION) {
                headers.insert(AUTHORIZATION, self.login().await?);
            }
            request.headers = headers;
            self.inner.send(request).await
        })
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
