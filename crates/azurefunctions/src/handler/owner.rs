//! Which conversation or run a caller means, and that it is the one of this caller.

use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::{AddressVersion, AgentSessionId};
use agent_framework_hosting::web::OwnerRule;
use agent_framework_hosting::{Owner, scoped_session_key};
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

impl AppHandler {
    /// The id for the scheduler of a run. `id` is what the caller sent.
    ///
    /// With a rule, it ends with a mark that comes from the owner and the rest of the id. A caller can send the id with or without its
    /// mark. The mark of another caller does not count: it becomes a part of an id that nobody has. So nobody can see whether another
    /// person has a run with an id.
    pub(super) fn run_id(
        &self,
        id: &str,
        request: impl FnOnce() -> Parts,
    ) -> Result<String, RequestError> {
        let Some(rule) = &self.0.settings.owner else {
            return Ok(id.to_owned());
        };
        let owner = owner_of(rule, &request())?;
        let mark = |id: &str| {
            let mut key = scoped_session_key(owner.as_str(), id)
                .map_err(|_| RequestError::new("The id of the run is empty."))?;
            key.truncate(MARK);
            Ok(key)
        };
        if let Some((start, end)) = id.rsplit_once('-')
            && !start.is_empty()
            && mark(start)? == end
        {
            return Ok(id.to_owned());
        }
        Ok(format!("{id}-{}", mark(id)?))
    }
}

/// The length of the mark in letters. They have 128 bits.
const MARK: usize = 32;

fn owner_of(rule: &OwnerRule, request: &Parts) -> Result<Owner, RequestError> {
    rule.owner(request).map_err(|_| {
        RequestError::with_status("The caller is not signed in.", StatusCode::UNAUTHORIZED)
    })
}

/// The key has the owner in it. So the id of another person means another conversation, and nobody can see whether it is there.
fn key_of(rule: &OwnerRule, request: &Parts, id: &str) -> Result<String, RequestError> {
    let owner = owner_of(rule, request)?;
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
