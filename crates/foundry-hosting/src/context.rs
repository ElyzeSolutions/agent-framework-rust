//! Who asks, and which call of the service it is.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::{HostError, HostResult};
use http::{HeaderMap, HeaderName, HeaderValue};

use crate::hash::sha256;
use crate::{HostConfig, headers};

/// The id that the service gave to one request. It stands for the user and the rights of the request.
///
/// Send it with each request to a service of the project, and only there. Nobody has to read it. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CallId(Arc<str>);

impl CallId {
    /// An id.
    pub fn new(id: impl Into<Arc<str>>) -> Self {
        Self(id.into())
    }

    /// The id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The header for a request to a service of the project. The id of the user never goes there: the service knows it from this id.
    #[must_use]
    pub fn header(&self) -> Option<(HeaderName, HeaderValue)> {
        let mut value = HeaderValue::from_str(&self.0).ok()?;
        value.set_sensitive(true);
        Some((HeaderName::from_static(headers::CALL_ID), value))
    }
}

impl fmt::Debug for CallId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CallId")
    }
}

/// What the service says about one request. All of it comes from headers that the service sets. Nothing comes from the body, which the
/// caller writes.
///
/// A tool and a middleware find it in the values of the run. `Debug` shows no id of a person.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RequestContext {
    /// The user. It is the same id for all agents.
    pub user_id: Option<Arc<str>>,
    /// The call.
    pub call_id: Option<CallId>,
    /// The session that the request names. A host fills it after it read the request, and [`RequestScope`] checks it.
    pub session_id: Option<Arc<str>>,
    /// The id of the request in the logs. The answer has it too.
    pub request_id: Arc<str>,
    /// The headers of the caller that start with `x-client-`.
    pub client_headers: BTreeMap<String, String>,
}

impl fmt::Debug for RequestContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.client_headers.keys().collect();
        f.debug_struct("RequestContext")
            .field("has_user", &self.user_id.is_some())
            .field("has_call", &self.call_id.is_some())
            .field("request_id", &self.request_id)
            .field("client_headers", &names)
            .finish_non_exhaustive()
    }
}

impl RequestContext {
    /// Reads the headers of a request.
    ///
    /// # Errors
    ///
    /// A header of the service is there two times. Then nobody can say which one the service wrote.
    pub fn from_headers(map: &HeaderMap, request_id: impl Into<Arc<str>>) -> HostResult<Self> {
        let clients = map.iter().filter_map(|(name, value)| {
            let name = name.as_str();
            let is_client = name.starts_with(headers::CLIENT_PREFIX);
            is_client.then(|| (name.to_owned(), text(value)))
        });
        Ok(Self {
            user_id: single(map, headers::USER_ID)?.map(Into::into),
            call_id: single(map, headers::CALL_ID)?.map(CallId::new),
            session_id: None,
            request_id: request_id.into(),
            client_headers: clients.collect(),
        })
    }
}

fn single(map: &HeaderMap, name: &'static str) -> HostResult<Option<String>> {
    let mut values = map.get_all(name).iter();
    let value = values.next().map(text);
    if values.next().is_some() {
        let text = format!("The header {name} must be there one time.");
        return Err(HostError::invalid(text).with_code("invalid_request"));
    }
    Ok(value.filter(|value| !value.trim().is_empty()))
}

/// A header is a list of bytes. Each byte is one letter, as HTTP says it.
fn text(value: &HeaderValue) -> String {
    value.as_bytes().iter().copied().map(char::from).collect()
}

/// The user and the sandbox of a request, after the check. State belongs to both together.
///
/// The ids that a caller can write, for example the one of an earlier answer, only find something inside of a scope.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RequestScope {
    session_id: Arc<str>,
    user_id: Option<Arc<str>>,
    call_id: Option<CallId>,
    is_hosted: bool,
}

/// It shows no id of a person.
impl fmt::Debug for RequestScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestScope")
            .field("is_hosted", &self.is_hosted)
            .finish_non_exhaustive()
    }
}

impl RequestScope {
    /// Checks who asks. In the service the sandbox comes from the settings, and the user and the call from the headers.
    ///
    /// `local_session_id` counts only on your own machine, when the request names no session.
    ///
    /// # Errors
    ///
    /// An id is missing, or the request names the session of another sandbox.
    pub fn new(
        config: &HostConfig,
        context: &RequestContext,
        local_session_id: Option<&str>,
    ) -> Result<Self> {
        let named = context.session_id.as_deref().filter(|id| !id.is_empty());
        let session_id = if config.is_hosted {
            check_identity(config, context, named)?;
            &*config.session_id
        } else {
            let local = named.or(local_session_id).filter(|id| !id.is_empty());
            local.ok_or_else(|| {
                refused("A Foundry agent session ID is required to handle the request.")
            })?
        };
        Ok(Self {
            session_id: session_id.into(),
            user_id: context.user_id.clone(),
            call_id: context.call_id.clone(),
            is_hosted: config.is_hosted,
        })
    }

    /// The same for a protocol whose address names the session, because the service routes each request with it. When the settings have
    /// no session, the one of the address counts. The user still comes from the header, so a wrong session finds nothing of another
    /// person.
    ///
    /// # Errors
    ///
    /// The same as for [`new`](Self::new).
    pub fn of_route(config: &HostConfig, context: &RequestContext, route: &str) -> Result<Self> {
        if !config.is_hosted || !config.session_id.trim().is_empty() {
            return Self::new(config, context, Some(route));
        }
        let config = HostConfig {
            session_id: route.to_owned(),
            ..config.clone()
        };
        Self::new(&config, context, None)
    }

    /// The session of the sandbox.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// The user. On your own machine there can be none.
    #[must_use]
    pub fn user_id(&self) -> Option<&str> {
        self.user_id.as_deref()
    }

    /// The call. It is another one for each request, so it is no part of the name of a state.
    #[must_use]
    pub const fn call_id(&self) -> Option<&CallId> {
        self.call_id.as_ref()
    }

    /// True in the service.
    #[must_use]
    pub const fn is_hosted(&self) -> bool {
        self.is_hosted
    }

    /// The name for the state of this user in this sandbox: 64 hexadecimal letters. It is the same as in Python.
    ///
    /// The two ids are the items of a list, so `a` with `b/c` differs from `a/b` with `c`. The name shows neither id.
    #[must_use]
    pub fn storage_key(&self) -> String {
        let user = self.user_id.as_deref();
        let both = serde_json::json!([user, &*self.session_id]);
        sha256(both.to_string().as_bytes())
    }
}

fn check_identity(
    config: &HostConfig,
    context: &RequestContext,
    named: Option<&str>,
) -> Result<()> {
    if config.session_id.trim().is_empty() {
        return Err(refused(
            "Foundry hosted requests require a platform FOUNDRY_AGENT_SESSION_ID.",
        ));
    }
    if named.is_some_and(|named| named != config.session_id) {
        return Err(refused(
            "The request agent_session_id does not match the platform session ID.",
        ));
    }
    let has_user = context.user_id.as_deref().is_some_and(is_named);
    let has_call = context.call_id.as_ref().is_some_and(|id| is_named(&id.0));
    if !(has_user && has_call) {
        return Err(refused(
            "Foundry hosted requests require a trusted user ID and call ID.",
        ));
    }
    Ok(())
}

fn is_named(id: &str) -> bool {
    !id.trim().is_empty()
}

fn refused(text: &str) -> Error {
    Error::new(ErrorKind::IntegrationInvalidAuth, text)
}
