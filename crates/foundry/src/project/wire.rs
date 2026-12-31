//! What goes around each request: the login, the headers, and the way to one part of a project.

use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_openai::client::TokenCredential;
use agent_framework_transport::usage::{self, FeatureMask};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::header::{AUTHORIZATION, USER_AGENT};
use http::{HeaderMap, HeaderValue};

use super::FOUNDRY_SCOPE;
use crate::features;

const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
const HOSTED_PRODUCT: &str = concat!(
    "foundry-hosting/agent-framework-rust/",
    env!("CARGO_PKG_VERSION")
);

/// Adds the login and the headers of a project.
pub(super) struct Wire {
    pub(super) inner: Arc<dyn Transport>,
    pub(super) headers: HeaderMap,
    pub(super) credential: Arc<dyn TokenCredential>,
    /// The `User-Agent` when nobody gave one.
    pub(super) product: Option<HeaderValue>,
    /// `None`: this service must not get the usage token.
    pub(super) usage: Option<&'static FeatureMask>,
}

/// The `User-Agent` of the framework, and the source of its usage token. The environment can turn both off.
pub(super) fn product(
    settings: &Settings,
    endpoint: &str,
    mask: &'static FeatureMask,
) -> (Option<HeaderValue>, Option<&'static FeatureMask>) {
    let is_on = |name| {
        let value = settings.text(name).unwrap_or_default();
        value.eq_ignore_ascii_case("true") || value == "1"
    };
    if is_on("AGENT_FRAMEWORK_USER_AGENT_DISABLED") {
        return (None, None);
    }
    let is_hosted = settings.text("FOUNDRY_HOSTING_ENVIRONMENT").is_some();
    let product = if is_hosted { HOSTED_PRODUCT } else { PRODUCT };
    let gets_token = !is_on(usage::DISABLED) && usage::is_approved(endpoint, &features::HOSTS);
    (
        Some(HeaderValue::from_static(product)),
        gets_token.then_some(mask),
    )
}

impl Wire {
    async fn login(&self) -> Result<HeaderValue, TransportError> {
        let failed = |text: &str| TransportError::new(TransportErrorKind::Credential, text);
        let token = self.credential.token(FOUNDRY_SCOPE).await;
        let token = token.map_err(|error| failed("there is no access token").with_source(error))?;
        let value = HeaderValue::from_str(&format!("Bearer {token}"));
        let mut value =
            value.map_err(|_| failed("the token has a letter that a header cannot have"))?;
        value.set_sensitive(true);
        Ok(value)
    }

    /// Writes the current usage token. An old one never goes out.
    fn stamp(&self, headers: &mut HeaderMap) {
        let Some(agent) = headers.get(USER_AGENT).and_then(|it| it.to_str().ok()) else {
            return;
        };
        let token = self.usage.and_then(FeatureMask::token);
        let stamped = usage::with_token(agent, token.as_deref());
        if stamped != agent
            && let Ok(value) = HeaderValue::from_str(&stamped)
        {
            headers.insert(USER_AGENT, value);
        }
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
            if let Some(product) = &self.product {
                headers.entry(USER_AGENT).or_insert_with(|| product.clone());
            }
            self.stamp(&mut headers);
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
