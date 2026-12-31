//! A toolbox of a Foundry project: tools and skills behind one MCP address.
//!
//! ```
//! use agent_framework_foundry::project::CachedCredential;
//! use agent_framework_foundry::toolbox::{FoundryToolbox, HostedRequest};
//! use agent_framework_core::Values;
//!
//! # fn example(credential: CachedCredential) -> Result<(), agent_framework_core::types::Error> {
//! let toolbox = FoundryToolbox::builder(credential)
//!     .endpoint("https://name.services.ai.azure.com/api/projects/demo/toolboxes/docs/mcp?api-version=v1")
//!     .build()?;
//! let skills = toolbox.skills().into_provider();
//! // An agent takes the toolbox as a source of tools, and the skills as a context provider. A host says for whom a run is:
//! let values = Values::new().with(HostedRequest::new().user("user-1").call("call-1"));
//! # Ok(())
//! # }
//! ```
//!
//! **Who asks.** The [`HostedRequest`] in the values of a run says it. Each call id has a connection, a list of tools and a cache of
//! skills of its own, and a tool that one user got does not run for another one.
//!
//! **Approval.** Without a setting of the program, the toolbox says which tools need the yes of a person, see
//! [`metadata_needs_approval`]. A tool without such a rule needs one.
//!
//! **Consent.** A tool can need a sign-in of the person on a page. Then the run pauses with a request for a consent. The link is never in
//! a log or in the text of an error. Only the level `trace` of the target `rmcp` has it, as each message of the server.

mod address;
mod builder;
mod caller;
mod consent;
mod links;
mod policy;
mod set;
mod skills;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session, Tool, ToolSource, Values};
use agent_framework_mcp::McpServer;

pub use builder::FoundryToolboxBuilder;
pub use caller::HostedRequest;
pub use consent::{ConsentNeed, ConsentNeeded, consent_requests};
pub use links::ConsentOrigins;
pub use policy::metadata_needs_approval;
pub use set::{ToolboxAnswer, ToolboxSet};
pub use skills::ToolboxSkills;

use agent_framework_transport::TokenCredential;
use caller::Callers;

/// The scope of the token for a toolbox.
pub const TOOLBOX_SCOPE: &str = "https://ai.azure.com/.default";

/// The tools and skills of one toolbox. All copies share its connections.
///
/// It connects with the first use. Give it to an agent as a source of tools. When the answer to a request of the platform is ready, end its
/// connection with [`end_request`](Self::end_request).
#[derive(Clone)]
pub struct FoundryToolbox {
    server: McpServer,
    callers: Arc<Callers>,
}

impl fmt::Debug for FoundryToolbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryToolbox")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

impl FoundryToolbox {
    /// A toolbox that signs in with this credential. It is asked before each call, so give a slow one as a
    /// [`CachedCredential`](crate::project::CachedCredential).
    pub fn builder(credential: impl TokenCredential + 'static) -> FoundryToolboxBuilder {
        FoundryToolboxBuilder::new(Arc::new(credential))
    }

    /// The name of the toolbox.
    #[must_use]
    pub fn name(&self) -> &str {
        self.server.name()
    }

    /// The server below, for example to call a tool or to read a resource without a model.
    #[must_use]
    pub const fn server(&self) -> &McpServer {
        &self.server
    }

    /// Connects for the request in these values and loads the tools.
    ///
    /// # Errors
    ///
    /// The credential, the connection or the list failed. With a [`ConsentNeeded`] in its causes, a person must give a consent first.
    pub async fn connect(&self, values: &Values) -> Result<()> {
        self.server.connect(values).await?;
        mark_feature_used(features::FOUNDRY_TOOLBOX);
        Ok(())
    }

    /// The tools for the request in these values. It connects when it must.
    ///
    /// # Errors
    ///
    /// As for [`connect`](Self::connect), or the toolbox describes the approval of a tool in a wrong way.
    pub async fn tools(&self, values: &Values, session: Option<&Session>) -> Result<Vec<Tool>> {
        let tools = self.server.tools(values, session).await?;
        mark_feature_used(features::FOUNDRY_TOOLBOX);
        Ok(tools)
    }

    /// Loads the tools again.
    ///
    /// # Errors
    ///
    /// As for [`tools`](Self::tools). Then no tool runs without an approval until a later load works.
    pub async fn reload(&self, values: &Values) -> Result<()> {
        self.server.reload(values).await
    }

    /// Ends the connection of the request in these values, after its open calls.
    ///
    /// # Errors
    ///
    /// The credential gave no token. Then the connection stays until newer ones need its place.
    pub async fn end_request(&self, values: &Values) -> Result<()> {
        self.server.close_for(values).await
    }

    /// Ends all connections, each after its open calls. The next use opens a new one.
    pub async fn close(&self) {
        self.server.close().await;
    }

    /// The skills of the toolbox. The tools of the same toolbox can be in use too.
    #[must_use]
    pub fn skills(&self) -> ToolboxSkills {
        ToolboxSkills::new(self.server.clone(), Arc::clone(&self.callers))
    }
}

impl ToolSource for FoundryToolbox {
    fn tools<'a>(
        &'a self,
        values: &'a Values,
        session: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(self.tools(values, session))
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.close().await;
            Ok(())
        })
    }
}
