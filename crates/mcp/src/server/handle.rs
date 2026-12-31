//! The server for the program.

use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Session, Tool, ToolContext, Values};
use futures_util::future::join_all;
use serde_json::Value;

use super::catalog::{Catalog, Entry};
use super::connection::Connection;
use super::discovery::List;
use super::{Core, McpServerBuilder};
use crate::link::{LinkFacts, McpConnector, McpLink, Target};
use crate::questions::Run;
use crate::{
    Completion, CompletionRequest, RemoteKind, RemoteTool, ServerAnswer, ServerCommand, on_demand,
};

const BOTH: [RemoteKind; 2] = [RemoteKind::Tool, RemoteKind::Prompt];

/// One MCP server. All copies share its connections.
///
/// It connects with the first use, and again after a loss. Each person has a connection and a list of tools of their own, see
/// [`Credentials`](crate::Credentials).
///
/// When the last copy is dropped, the tools that a run still has go on to work. The connections end with the last tool. Call
/// [`close`](Self::close) to end them now.
#[derive(Clone)]
pub struct McpServer(Arc<Handle>);

struct Handle {
    core: Arc<Core>,
    loaders: OnceLock<Vec<Tool>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.core.is_abandoned.store(true, Ordering::Release);
        for connection in self.core.pool.all() {
            connection.set_catalog(Catalog::default());
        }
    }
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("name", &self.name())
            .field("target", &self.target())
            .finish_non_exhaustive()
    }
}

impl McpServer {
    /// A server over HTTP ("streamable HTTP"). It needs the feature `http`, which is on by default. Without it,
    /// [`build`](McpServerBuilder::build) gives an error.
    pub fn http(name: impl Into<String>, url: impl Into<String>) -> McpServerBuilder {
        McpServerBuilder::http(name.into(), url.into())
    }

    /// A server that runs as a child process and speaks over its pipes.
    pub fn stdio(name: impl Into<String>, command: ServerCommand) -> McpServerBuilder {
        McpServerBuilder::stdio(name.into(), command)
    }

    /// A server with a connector of the program, for example in memory.
    pub fn from_connector(
        name: impl Into<String>,
        connector: Arc<dyn McpConnector>,
    ) -> McpServerBuilder {
        McpServerBuilder::from_connector(name.into(), connector)
    }

    /// A server with an open connection of the program. This crate can not open it again after a loss, and all persons share it.
    pub fn from_link(name: impl Into<String>, link: Arc<dyn McpLink>) -> McpServerBuilder {
        McpServerBuilder::from_link(name.into(), link)
    }

    pub(crate) fn new(core: Core) -> Self {
        Self(Arc::new(Handle {
            core: Arc::new(core),
            loaders: OnceLock::new(),
        }))
    }

    pub(crate) fn core(&self) -> &Arc<Core> {
        &self.0.core
    }

    /// The name of the server in this program.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.core().settings.name
    }

    /// What the server is for.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.core().settings.description.as_deref()
    }

    /// Where the server is.
    #[must_use]
    pub fn target(&self) -> &Target {
        self.core().connector.target()
    }

    /// Connects and loads the lists. Without it the first use does this.
    ///
    /// # Errors
    ///
    /// The credentials, the connection or a list failed. The server stays usable, and the next use tries again.
    pub async fn connect(&self, values: &Values) -> Result<()> {
        let connection = self.core().connection(values).await?;
        self.load(&connection).await
    }

    async fn load(&self, connection: &Arc<Connection>) -> Result<()> {
        self.core().open(connection).await?;
        self.core().load_missing(connection, &BOTH).await
    }

    /// Loads the lists again, also when they are new.
    ///
    /// # Errors
    ///
    /// As for [`connect`](Self::connect). The old lists stay.
    pub async fn reload(&self, values: &Values) -> Result<()> {
        let connection = self.core().connection(values).await?;
        self.core().reload(&connection, &BOTH).await
    }

    /// True when the connection of this person is open.
    ///
    /// # Errors
    ///
    /// The credentials failed.
    pub async fn is_connected(&self, values: &Values) -> Result<bool> {
        Ok(self.core().connection(values).await?.is_open())
    }

    /// Ends all connections, each after its open calls. The next use opens a new one.
    ///
    /// The connections also close when nobody waits for this any more.
    ///
    /// Do not wait for it inside of a call of this server, for example in the approval of a sampling request.
    pub async fn close(&self) {
        let connections = self.core().pool.all();
        // All start at once. So a slow one does not keep the others open, also when the caller goes away.
        join_all(connections.iter().map(Connection::close)).await;
    }

    /// Ends the connection of the person in these values, after its open calls, and forgets its lists. The next use opens a new one.
    ///
    /// Use it when the work of a [`scope`](crate::CallHeaders::scope) is done. Without it, the connection stays until many newer ones
    /// need its place.
    ///
    /// # Errors
    ///
    /// The credentials failed, so nobody knows which connection it is.
    pub async fn close_for(&self, values: &Values) -> Result<()> {
        self.core().close_for(values).await
    }

    /// The tools and prompts for a run of this person. It connects when it must.
    ///
    /// With [`OnDemand`](crate::OnDemand) these are the tools that load others, and the ones that this session loaded before.
    ///
    /// # Errors
    ///
    /// As for [`connect`](Self::connect).
    pub async fn tools(&self, values: &Values, session: Option<&Session>) -> Result<Vec<Tool>> {
        let connection = self.core().connection(values).await?;
        self.load(&connection).await?;
        self.tools_of(&connection, session)
    }

    /// The same, for a server that can be down: after a failure it is not asked again for this person until the time is over.
    pub(crate) async fn tools_or_rest(
        &self,
        values: &Values,
        session: Option<&Session>,
        rest: std::time::Duration,
    ) -> Result<Vec<Tool>> {
        let connection = self.core().connection(values).await?;
        if let Some(error) = connection.rest_error() {
            return Err(error);
        }
        self.load(&connection)
            .await
            .inspect_err(|error| connection.rest(rest, error.clone()))?;
        self.tools_of(&connection, session)
    }

    /// The tools of the open connection that all persons share. It asks nothing.
    pub(super) fn shared_tools(&self) -> Vec<Tool> {
        if self.core().settings.credentials.is_some() {
            return Vec::new();
        }
        let connection = self.core().pool.shared();
        let connection = connection.filter(|connection| connection.is_open());
        let tools = connection.map(|connection| self.tools_of(&connection, None));
        tools.and_then(Result::ok).unwrap_or_default()
    }

    fn tools_of(&self, connection: &Connection, session: Option<&Session>) -> Result<Vec<Tool>> {
        let entries = self.core().visible(&connection.catalog());
        let Some(settings) = &self.core().settings.on_demand else {
            return Ok(entries.into_iter().map(|entry| entry.tool).collect());
        };
        let loaders = self
            .0
            .loaders
            .get_or_init(|| on_demand::loaders(self.core()));
        on_demand::first_tools(self.core(), settings, loaders, entries, session)
    }

    /// What the server said last about its tools and prompts. It has also what the settings leave out, and it asks nothing.
    ///
    /// # Errors
    ///
    /// The credentials failed.
    pub async fn remote_tools(&self, values: &Values) -> Result<Vec<Arc<RemoteTool>>> {
        let catalog = self.core().connection(values).await?.catalog();
        Ok(catalog.entries().map(Entry::remote).collect())
    }

    /// Asks the server for the definitions of its tools, as JSON of the protocol. The limits of the lists hold. It changes nothing for
    /// the other calls.
    ///
    /// # Errors
    ///
    /// The credentials, the connection or the list failed.
    pub async fn list_tools(&self, values: &Values) -> Result<Vec<JsonMap>> {
        let connection = self.core().connection(values).await?;
        self.core().definitions(&connection, List::Tools).await
    }

    /// Asks the server for the list of its resources, as JSON of the protocol. The limits of the lists hold. A server without resources gives
    /// an empty list.
    ///
    /// # Errors
    ///
    /// The credentials, the connection or the list failed.
    pub async fn list_resources(&self, values: &Values) -> Result<Vec<JsonMap>> {
        self.resources(List::Resources, values).await
    }

    /// The same for the templates of addresses, for example `file:///{path}`. The program puts the values in.
    ///
    /// # Errors
    ///
    /// The credentials, the connection or the list failed.
    pub async fn list_resource_templates(&self, values: &Values) -> Result<Vec<JsonMap>> {
        self.resources(List::Templates, values).await
    }

    async fn resources(&self, list: List, values: &Values) -> Result<Vec<JsonMap>> {
        let connection = self.core().connection(values).await?;
        let open = self.core().open(&connection).await?;
        if !open.link.facts().resources {
            return Ok(Vec::new());
        }
        self.core().definitions(&connection, list).await
    }

    /// Asks the server for values that fit what a person typed for an argument of a prompt or of a template.
    ///
    /// Do not ask for each key: wait until the person stops for a moment.
    ///
    /// # Errors
    ///
    /// The server did not answer, or it does not have this feature.
    pub async fn complete(
        &self,
        request: &CompletionRequest,
        values: &Values,
    ) -> Result<Completion> {
        self.core().complete(request, values).await
    }

    /// What the server said about itself. It connects when it must.
    ///
    /// # Errors
    ///
    /// The credentials or the connection failed.
    pub async fn facts(&self, values: &Values) -> Result<LinkFacts> {
        let connection = self.core().connection(values).await?;
        Ok(self.core().open(&connection).await?.link.facts().clone())
    }

    /// Calls a tool by the name that the server uses. With a [guard](McpServerBuilder::guard), the tool must be in the list of the
    /// server.
    ///
    /// # Errors
    ///
    /// The server did not answer, or the tool failed. The [`McpError`](crate::McpError) is in the chain of causes.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: JsonMap,
        values: &Values,
    ) -> Result<Vec<Content>> {
        let core = self.core();
        // The guard needs the definition. Nothing is sent when it is not there, and a finished call is never lost for it.
        let has_guard = core.settings.guard.is_some() && core.settings.load_tools;
        let remote = if has_guard {
            let connection = core.connection(values).await?;
            core.load_missing(&connection, &[RemoteKind::Tool]).await?;
            let remote = connection.catalog().find(RemoteKind::Tool, name);
            Some(remote.ok_or_else(|| not_listed(name))?)
        } else {
            None
        };
        let called = core
            .call_tool(name, None, arguments, Run::new(values))
            .await?;
        let label = called.label();
        let contents = called.into_plain_contents(&core.settings);
        core.guarded((None, remote.as_deref()), label.as_ref(), contents)
    }

    /// Calls a tool and gives the whole result as JSON of the protocol, also when the tool failed.
    ///
    /// # Errors
    ///
    /// The server did not answer.
    pub async fn call_tool_raw(
        &self,
        name: &str,
        arguments: JsonMap,
        values: &Values,
    ) -> Result<JsonMap> {
        let result = self
            .core()
            .call_tool(name, None, arguments, Run::new(values))
            .await?;
        Ok(result.into_json())
    }

    /// Fills a prompt by the name that the server uses, and gives its text.
    ///
    /// # Errors
    ///
    /// The server did not answer, or it does not have the prompt.
    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: JsonMap,
        values: &Values,
    ) -> Result<String> {
        let filled = self.core().get_prompt(name, None, arguments, values);
        filled.await?.0
    }

    /// Reads a resource. The result is JSON of the protocol.
    ///
    /// # Errors
    ///
    /// The server did not answer, or it does not have the resource.
    pub async fn read_resource(&self, uri: &str, values: &Values) -> Result<JsonMap> {
        self.core().read_resource(uri, values).await
    }
}

impl Core {
    /// Shows the guard what an answer gives. `source` is the call that gets it, and the tool or the prompt that answered.
    pub(crate) fn guarded(
        &self,
        source: (Option<&ToolContext>, Option<&RemoteTool>),
        label: Option<&Value>,
        mut contents: Result<Vec<Content>>,
    ) -> Result<Vec<Content>> {
        let Some(guard) = &self.settings.guard else {
            return contents;
        };
        let (context, remote) = source;
        let answer = ServerAnswer {
            context,
            remote,
            label,
            server: &self.settings.name,
            url: self.url(),
        };
        guard.answer(answer, &mut contents);
        contents
    }

    /// Scheme, host and port of an HTTP server.
    pub(crate) fn url(&self) -> Option<&str> {
        match self.connector.target() {
            Target::Http { origin, .. } => Some(origin),
            _ => None,
        }
    }

    /// The tools and prompts that the settings allow.
    pub(crate) fn visible(&self, catalog: &Catalog) -> Vec<Entry> {
        let is_allowed = |entry: &&Entry| self.settings.is_allowed(&entry.remote());
        catalog.entries().filter(is_allowed).cloned().collect()
    }
}

fn not_listed(name: &str) -> Error {
    let text =
        format!("The MCP server lists no tool '{name}', so the guard knows nothing about it.");
    Error::new(ErrorKind::ToolExecution, text)
}
