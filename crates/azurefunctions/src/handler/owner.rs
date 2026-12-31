//! Which conversation a caller means, and that it is the one of this caller.

use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::{AddressVersion, AgentSessionId};
use agent_framework_hosting::scoped_session_key;
use agent_framework_hosting::web::OwnerRule;
use http::request::Parts;
use http::{HeaderMap, Method, Request, StatusCode};

use super::AppHandler;
use super::run::random_id;
use crate::{HttpRequest, RequestError};

/// A conversation, and its id as the caller sends it again.
pub(super) struct Conversation {
    pub(super) address: AgentSessionId,
    pub(super) id: String,
}

impl AppHandler {
    /// The conversation of a caller. `id` is what the caller sent, `None` for a new conversation.
    ///
    /// An address in the id loses its agent: a caller cannot leave the agent of the route.
    pub(super) fn conversation(
        &self,
        agent: &str,
        id: Option<&str>,
        request: impl FnOnce() -> Parts,
    ) -> Result<Conversation, RequestError> {
        let settings = &self.0.settings;
        let version = settings.address_version;
        if let Some(rule) = &settings.owner {
            let id = id.map_or_else(random_id, str::to_owned);
            let key = key_of(rule, &request(), &id)?;
            let address = AgentSessionId::new(agent, key).with_version(version);
            return Ok(Conversation { address, id });
        }
        let Some(id) = id else {
            let address = AgentSessionId::random(agent).with_version(version);
            let id = text_of(&address);
            return Ok(Conversation { address, id });
        };
        let refused = |why: &str| RequestError::new(format!("Invalid session ID: {why}"));
        let address = AgentSessionId::parse(id, Some(agent), None)
            .map_err(|_| refused("its generation is not known."))?;
        // The Python programs that use the same conversations cannot have another key.
        let name = address.entity_name().unwrap_or_default();
        EntityId::python(&name, &address.key)
            .map_err(|_| refused("its key must have a character and no '@'."))?;
        let id = id.to_owned();
        Ok(Conversation { address, id })
    }
}

/// The key has the owner in it. So the id of another person means another conversation, and nobody can see whether it is there.
fn key_of(rule: &OwnerRule, request: &Parts, id: &str) -> Result<String, RequestError> {
    let owner = rule.owner(request).map_err(|_| {
        RequestError::with_status("The caller is not signed in.", StatusCode::UNAUTHORIZED)
    })?;
    scoped_session_key(owner.as_str(), id)
        .map_err(|_| RequestError::new("Invalid session ID: it is empty."))
}

/// The id of a conversation as its caller can send it again.
fn text_of(address: &AgentSessionId) -> String {
    match address.version {
        AddressVersion::V1 => address.key.clone(),
        AddressVersion::V2 => address.to_string(),
    }
}

/// What the rule can read of a request over HTTP.
pub(super) fn parts_of(request: &HttpRequest) -> Parts {
    parts(request.method.clone(), &request.url, &request.headers)
}

/// What the rule can read of a call of a tool: the headers.
pub(super) fn parts_of_tool(headers: &HeaderMap) -> Parts {
    parts(Method::POST, "/", headers)
}

fn parts(method: Method, url: &str, headers: &HeaderMap) -> Parts {
    let (mut parts, ()) = Request::new(()).into_parts();
    parts.method = method;
    // An address that is not valid stays away. The rule then sees `/`.
    if let Ok(uri) = url.parse() {
        parts.uri = uri;
    }
    parts.headers = headers.clone();
    parts
}
