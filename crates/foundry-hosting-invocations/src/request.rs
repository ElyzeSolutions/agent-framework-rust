//! One request, and for whom it is.

use std::fmt::{self, Write as _};
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_foundry::toolbox::HostedRequest;
use agent_framework_foundry_hosting::{
    ErrorSource, HostConfig, InvalidHostedRequest, RequestContext, RequestScope,
};
use axum::extract::Query;
use http::{HeaderMap, Uri};
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::failure::Failure;

/// The longest id that a caller can choose.
const LONGEST_ID: usize = 256;
const SESSION: &str = "agent_session_id";

/// One request to `POST /invocations`, for a parser and for a function that makes an agent.
///
/// `Debug` shows neither the body nor the headers.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct InvocationRequest {
    /// Who asks, as the service says it. Use only this value for a decision about rights.
    pub context: RequestContext,
    /// The id of this call.
    pub invocation_id: Arc<str>,
    /// All headers. They can hold a credential.
    pub headers: HeaderMap,
    /// The address with its query.
    pub uri: Uri,
    /// The body.
    pub body: Vec<u8>,
}

impl fmt::Debug for InvocationRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InvocationRequest")
            .field("context", &self.context)
            .field("invocation_id", &self.invocation_id)
            .field("body", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl InvocationRequest {
    /// Reads the body as JSON.
    ///
    /// # Errors
    ///
    /// The body is no JSON, or it has another form. The caller gets a general text about it.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|error| {
            // The text of the parser can have a part of the body.
            let text = if error.is_data() {
                "The request body has a wrong form."
            } else {
                "The request body is not valid JSON."
            };
            InvalidHostedRequest::new(text).into()
        })
    }
}

/// Tells a toolbox for whom a run is. All of it comes from the headers of the service.
pub(crate) fn asker(context: &RequestContext) -> HostedRequest {
    let mut asker = HostedRequest::new();
    if let Some(user) = &context.user_id {
        asker = asker.user(user.to_string());
    }
    if let Some(call) = &context.call_id {
        asker = asker.call(call.as_str());
    }
    asker
}

/// An id that is safe in a header and in a log.
pub(crate) fn plain_id(id: &str) -> Option<&str> {
    let is_plain = |letter: u8| letter.is_ascii_alphanumeric() || b"-_.:".contains(&letter);
    (!id.is_empty() && id.len() <= LONGEST_ID && id.bytes().all(is_plain)).then_some(id)
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The session of a request, after the check. It has no `Debug`, because the id names the user.
#[derive(Clone)]
pub(crate) struct Place {
    /// The id that the caller knows.
    pub(crate) session: Arc<str>,
    /// The id of the agent session. In the service it also names the user.
    pub(crate) id: String,
    /// The user and the sandbox. On your own machine there is none.
    pub(crate) scope: Option<RequestScope>,
}

/// Finds the session of a request, and writes it into the context.
pub(crate) fn place(
    config: &HostConfig,
    uri: &Uri,
    context: &mut RequestContext,
) -> Result<Place, Failure> {
    let query = Query::<Vec<(String, String)>>::try_from_uri(uri);
    let query = query.map_or_default(|Query(query)| query);
    let named = query.into_iter().filter(|(name, _)| name == SESSION);
    let named: Vec<String> = named.map(|(_, id)| id).collect();
    if config.is_hosted {
        return hosted(config, &named, context);
    }
    let named = named.last().filter(|id| !id.is_empty());
    let session = match named {
        Some(id) => plain_id(id).map(str::to_owned),
        None => Some(config.session_id.clone()).filter(|id| !id.trim().is_empty()),
    };
    let session: Arc<str> = session.unwrap_or_else(new_id).into();
    context.session_id = Some(Arc::clone(&session));
    Ok(Place {
        id: session.to_string(),
        session,
        scope: None,
    })
}

fn hosted(
    config: &HostConfig,
    named: &[String],
    context: &mut RequestContext,
) -> Result<Place, Failure> {
    let refuse = |text: &str| Failure::setup(text.to_owned(), ErrorSource::Platform);
    if context.user_id.is_none() {
        return Err(refuse(
            "The hosted environment is missing user_id in the request context.",
        ));
    }
    if named.len() > 1 {
        return Err(refuse(
            "Hosted Invocations requires exactly one agent_session_id query parameter.",
        ));
    }
    let named = named.first().map(String::as_str);
    context.session_id = named.map(Into::into);
    let scope = if config.session_id.trim().is_empty() {
        let route = named.and_then(plain_id).ok_or_else(|| {
            refuse(
                "Hosted Invocations without FOUNDRY_AGENT_SESSION_ID require an explicit routed agent_session_id query parameter.",
            )
        })?;
        RequestScope::of_route(config, context, route)
    } else {
        RequestScope::new(config, context, None)
    };
    // The texts of a scope come from the host itself.
    let scope = scope.map_err(|error| refuse(error.message()))?;
    let session: Arc<str> = scope.session_id().into();
    context.session_id = Some(Arc::clone(&session));
    Ok(Place {
        id: both(&session, scope.user_id().unwrap_or_default()),
        session,
        scope: Some(scope),
    })
}

/// The two ids as a list in JSON, so `a` with `b,c` differs from `a,b` with `c`. Python writes only ASCII, and both must find the same
/// session.
fn both(session: &str, user: &str) -> String {
    let mut text = String::new();
    for letter in json!([session, user]).to_string().chars() {
        if letter.is_ascii() {
            text.push(letter);
            continue;
        }
        for unit in letter.encode_utf16(&mut [0; 2]) {
            // A `String` never refuses a text.
            let _ = write!(text, "\\u{unit:04x}");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::both;

    /// The text that `json.dumps` of Python gives.
    #[test]
    fn a_name_is_the_same_as_in_python() {
        assert_eq!(both("a,b", "c\"\\"), r#"["a,b","c\"\\"]"#);
        assert_eq!(both("é", "\u{1f600}"), r#"["\u00e9","\ud83d\ude00"]"#);
    }
}
