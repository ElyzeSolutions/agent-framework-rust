//! For whom a request to a toolbox is.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{CallHeaders, Credentials};
use agent_framework_transport::TokenCredential;
use http::header::AUTHORIZATION;
use http::{HeaderMap, HeaderName, HeaderValue};

use crate::project::wrong;

const CALL_ID: HeaderName = HeaderName::from_static("x-agent-foundry-call-id");
const FEATURES: HeaderName = HeaderName::from_static("foundry-features");
const TOOLBOXES: &str = "Toolboxes=V1Preview";

/// What the platform says about the request that an agent answers now. A host puts it into the [`Values`] of the run.
///
/// Take it only from the platform, after the host checked the request, and never from the text of a user: it decides whose data a tool
/// sees. `Debug` does not show the values.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostedRequest {
    /// The user for whom the run is. Connections, tools and skills of two users are never mixed.
    pub user_id: Option<String>,
    /// The id of the call. The toolbox gets it in the header `x-agent-foundry-call-id` and finds the user with it.
    pub call_id: Option<String>,
    /// The name of one run. With it, two runs of the same call have connections of their own, and the end of one does not touch the other.
    pub run_id: Option<String>,
}

impl HostedRequest {
    /// A request of nobody.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the user.
    #[must_use]
    pub fn user(mut self, id: impl Into<String>) -> Self {
        self.user_id = Some(id.into());
        self
    }

    /// Sets the id of the call.
    #[must_use]
    pub fn call(mut self, id: impl Into<String>) -> Self {
        self.call_id = Some(id.into());
        self
    }

    /// Gives this run connections of its own. End them with [`FoundryToolbox::end_request`](super::FoundryToolbox::end_request).
    #[must_use]
    pub fn run(mut self, id: impl Into<String>) -> Self {
        self.run_id = Some(id.into());
        self
    }
}

impl fmt::Debug for HostedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostedRequest")
            .field("has_user_id", &self.user_id.is_some())
            .field("has_call_id", &self.call_id.is_some())
            .field("has_run_id", &self.run_id.is_some())
            .finish()
    }
}

/// Gives headers of the program for the values of a run.
pub(super) type OwnHeaders = Arc<dyn Fn(&Values) -> Result<HeaderMap> + Send + Sync>;

/// Knows the headers of each caller.
pub(super) struct Callers {
    pub(super) credential: Arc<dyn TokenCredential>,
    pub(super) token_scope: String,
    pub(super) features: HeaderValue,
    pub(super) own_headers: Option<OwnHeaders>,
}

/// One caller without the token, because a new token is no other caller.
pub(super) struct Caller {
    pub(super) key: CallerKey,
    headers: HeaderMap,
}

/// Two requests with the same key can share a connection and what was read over it. It can hold a secret, so it has no `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CallerKey {
    user: Option<String>,
    run: Option<String>,
    /// The names and values of all headers, sorted.
    headers: Vec<(String, Vec<u8>)>,
}

impl Callers {
    pub(super) fn caller(&self, values: &Values) -> Result<Caller> {
        let own = self.own_headers.as_ref();
        let mut headers = own.map_or_else(|| Ok(HeaderMap::new()), |give| give(values))?;
        // What the platform says wins, also when it says nothing.
        for name in [CALL_ID, FEATURES, AUTHORIZATION] {
            headers.remove(name);
        }
        let request = values.get::<HostedRequest>();
        if let Some(id) = request.and_then(|request| request.call_id.as_deref())
            && !id.trim().is_empty()
        {
            let id = HeaderValue::from_str(id)
                .map_err(|_| wrong("The call id of the platform cannot be in a header."))?;
            headers.insert(CALL_ID, id);
        }
        let pairs = headers.iter();
        let mut pairs: Vec<_> = pairs
            .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            .collect();
        pairs.sort();
        let key = CallerKey {
            user: request.and_then(|request| request.user_id.clone()),
            run: request.and_then(|request| request.run_id.clone()),
            headers: pairs,
        };
        headers.insert(FEATURES, self.features.clone());
        Ok(Caller { key, headers })
    }

    async fn call_headers(&self, values: &Values) -> Result<CallHeaders> {
        let Caller { key, mut headers } = self.caller(values)?;
        let token = self.credential.token(&self.token_scope).await;
        let token = token.map_err(|error| {
            let text = "The credential gave no token for the toolbox.";
            Error::new(ErrorKind::IntegrationInvalidAuth, text).with_source(error)
        })?;
        let mut token = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| wrong("The token for the toolbox cannot be in a header."))?;
        token.set_sensitive(true);
        headers.insert(AUTHORIZATION, token);
        // The connection belongs to these headers. Else one call could send the id of another call of the same user.
        let scope = serde_json::to_string(&(&key.run, &key.headers)).map_err(Error::other)?;
        let mut call = CallHeaders::new(headers).within(scope);
        call.principal = key.user;
        Ok(call)
    }
}

impl Credentials for Callers {
    fn headers<'a>(&'a self, values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        Box::pin(self.call_headers(values))
    }
}

/// The features that this program asks for. The one for toolboxes must be there.
pub(super) fn features(more: Option<&str>) -> Result<HeaderValue> {
    let more = more.filter(|more| !more.trim().is_empty());
    let text = more.map_or_else(
        || TOOLBOXES.to_owned(),
        |more| {
            let mut parts = more.split(',').map(str::trim);
            if parts.any(|part| part.eq_ignore_ascii_case(TOOLBOXES)) {
                more.to_owned()
            } else {
                format!("{TOOLBOXES},{more}")
            }
        },
    );
    HeaderValue::from_str(&text)
        .map_err(|_| wrong("FOUNDRY_AGENT_TOOLSET_FEATURES cannot be in a header."))
}
