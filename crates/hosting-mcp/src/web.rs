//! The server over HTTP.

use std::convert::Infallible;
use std::sync::Arc;

use agent_framework_hosting::web::{OwnerRule, WebLimits};
use axum::Router;
use axum::extract::Request;
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse as _, Response};
use http::request::Parts;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

use crate::{AgentMcpServer, McpOwnerRule};

/// The names under which callers reach a server. A request to another name is refused, so a web page cannot make the browser of a person
/// call a server on the computer or in the network of this person.
#[derive(Debug, Clone, Default)]
pub struct McpHosts {
    hosts: Vec<String>,
    origins: Vec<String>,
}

impl McpHosts {
    /// Only this computer: `localhost`, `127.0.0.1` and `::1`.
    #[must_use]
    pub fn local() -> Self {
        Self::names(["localhost", "127.0.0.1", "::1"])
    }

    /// These names, with or without a port: `agents.example.com`.
    pub fn names<N: Into<String>>(names: impl IntoIterator<Item = N>) -> Self {
        Self {
            hosts: names.into_iter().map(Into::into).collect(),
            origins: Vec::new(),
        }
    }

    /// The web pages that may call the server, as `https://app.example.com:443`. Without this setting no page may do it. Programs that
    /// are no page are not affected.
    #[must_use]
    pub fn pages<N: Into<String>>(mut self, origins: impl IntoIterator<Item = N>) -> Self {
        self.origins = origins.into_iter().map(Into::into).collect();
        self
    }
}

impl AgentMcpServer {
    /// The server as a router, at the path `/`. Use `Router::new().nest_service("/mcp", router)` for another one.
    ///
    /// The rule finds the owner of each request, and takes the place of the one of the server. A request without an owner gets the status
    /// 401 before the server reads it. The server keeps no session of the protocol, so each process can answer each request. The
    /// conversations of the tools are in the store of their [`AgentState`](agent_framework_hosting::AgentState).
    ///
    /// A caller stops a call when it closes the request. The message `notifications/cancelled` of older clients does nothing here: without
    /// a session nobody knows which call it means.
    pub fn router(&self, owner: OwnerRule, hosts: McpHosts, limits: WebLimits) -> Router {
        let mut server = self.clone();
        let rule = owner.clone();
        server.owners = McpOwnerRule::new(move |context| {
            let request = context.extensions.get::<Parts>()?;
            rule.owner(request).ok()
        });
        // An empty list would let each name in.
        let names = if hosts.hosts.is_empty() {
            McpHosts::local().hosts
        } else {
            hosts.hosts
        };
        let config = StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_sse_keep_alive(Some(limits.silence))
            .with_max_request_body_bytes(limits.body)
            .with_allowed_hosts(names)
            .with_allowed_origins(hosts.origins)
            .enforce_origin_validation();
        let sessions = Arc::new(NeverSessionManager::default());
        let service = StreamableHttpService::new(move || Ok(server.clone()), sessions, config);
        let service = Router::new().fallback_service(service);
        service.layer(from_fn(move |request, next| {
            signed_in(owner.clone(), request, next)
        }))
    }
}

async fn signed_in(owner: OwnerRule, request: Request, next: Next) -> Result<Response, Infallible> {
    let (parts, body) = request.into_parts();
    if let Err(error) = owner.owner(&parts) {
        return Ok(error.into_response());
    }
    Ok(next.run(Request::from_parts(parts, body)).await)
}
