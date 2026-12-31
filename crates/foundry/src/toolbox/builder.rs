//! What a program can say about a toolbox.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{Environment, Values};
use agent_framework_mcp::{ApprovalRule, McpServer, McpServerBuilder};
use agent_framework_transport::TokenCredential;
use http::HeaderMap;

use super::caller::{Callers, OwnHeaders, features};
use super::{
    ConsentOrigins, FoundryToolbox, TOOLBOX_SCOPE, address, consent, metadata_needs_approval,
};

const TIMEOUT: Duration = Duration::from_mins(2);

type Change = Box<dyn FnOnce(McpServerBuilder) -> McpServerBuilder + Send>;

/// Makes a [`FoundryToolbox`].
#[must_use = "a builder does nothing until `build`"]
pub struct FoundryToolboxBuilder {
    credential: Arc<dyn TokenCredential>,
    token_scope: String,
    endpoint: Option<String>,
    in_project: Option<(String, String)>,
    name: Option<String>,
    approval: Option<ApprovalRule>,
    origins: ConsentOrigins,
    own_headers: Option<OwnHeaders>,
    environment: Environment,
    allows_any_endpoint: bool,
    change: Option<Change>,
}

impl FoundryToolboxBuilder {
    pub(super) fn new(credential: Arc<dyn TokenCredential>) -> Self {
        Self {
            credential,
            token_scope: TOOLBOX_SCOPE.to_owned(),
            endpoint: None,
            in_project: None,
            name: None,
            approval: None,
            origins: ConsentOrigins::default(),
            own_headers: None,
            environment: Environment::default(),
            allows_any_endpoint: false,
            change: None,
        }
    }

    /// The MCP address of the toolbox. Without it, the address comes from the variable `TOOLBOX_ENDPOINT`, or from
    /// `FOUNDRY_PROJECT_ENDPOINT` and `TOOLBOX_NAME`.
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// The address of the project and the name of the toolbox in it.
    pub fn in_project(mut self, project: impl Into<String>, name: impl Into<String>) -> Self {
        self.in_project = Some((project.into(), name.into()));
        self
    }

    /// The name of the toolbox in this program. The default is `TOOLBOX_NAME`, or the name in the address.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Which tools need the yes of a person. It takes the place of the rules of the toolbox, see [`metadata_needs_approval`].
    pub fn approval(mut self, approval: impl Into<ApprovalRule>) -> Self {
        self.approval = Some(approval.into());
        self
    }

    /// The places of the pages for a consent. The default is [`ConsentOrigins::known`].
    pub fn consent_origins(mut self, origins: ConsentOrigins) -> Self {
        self.origins = origins;
        self
    }

    /// The scope of the token, for another cloud. The default is [`TOOLBOX_SCOPE`].
    pub fn token_scope(mut self, scope: impl Into<String>) -> Self {
        self.token_scope = scope.into();
        self
    }

    /// Headers of the program for each run. An error stops the request. Requests with other headers have another connection. The headers of
    /// the platform and the token win.
    pub fn headers(
        mut self,
        give: impl Fn(&Values) -> Result<HeaderMap> + Send + Sync + 'static,
    ) -> Self {
        self.own_headers = Some(Arc::new(give));
        self
    }

    /// Other variables than the ones of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Allows an address that is not an `https` address of Foundry, for example of another cloud. It gets the token of the agent and the
    /// headers of the platform, so use it only for a server that you trust with them.
    pub const fn allow_non_foundry_endpoint(mut self, allow: bool) -> Self {
        self.allows_any_endpoint = allow;
        self
    }

    /// Changes the settings of the MCP server, for example its limits or the prefix of the names. The credentials, the approval, the
    /// explanation of errors and the texts in traces belong to the toolbox: it sets them last.
    pub fn server(
        mut self,
        change: impl FnOnce(McpServerBuilder) -> McpServerBuilder + Send + 'static,
    ) -> Self {
        self.change = Some(Box::new(change));
        self
    }

    /// Checks the settings. No request is sent, and no token is asked for.
    ///
    /// # Errors
    ///
    /// The address is missing or does not belong to Foundry, or another setting has a wrong value.
    pub fn build(self) -> Result<FoundryToolbox> {
        let environment = &self.environment;
        let endpoint = match (self.endpoint, &self.in_project) {
            (Some(endpoint), _) if !endpoint.is_empty() => endpoint,
            (_, Some((project, name))) => address::of_project(project, name)?,
            _ => address::from_environment(environment)?,
        };
        if !self.allows_any_endpoint {
            address::check(&endpoint)?;
        }
        let filled = |name: Option<String>| name.filter(|name| !name.is_empty());
        let name = filled(self.name).or(self.in_project.map(|(_, name)| name));
        let name = name.or_else(|| filled(environment.get("TOOLBOX_NAME")));
        let name = name.unwrap_or_else(|| address::name_in(&endpoint).to_owned());
        let more = environment.get("FOUNDRY_AGENT_TOOLSET_FEATURES");
        let callers = Arc::new(Callers {
            credential: self.credential,
            token_scope: self.token_scope,
            features: features(more.as_deref())?,
            own_headers: self.own_headers,
        });
        let mut server = McpServer::http(name.as_str(), endpoint)
            .load_prompts(false)
            .request_timeout(TIMEOUT);
        if let Some(change) = self.change {
            server = change(server);
        }
        let approval = self.approval;
        let approval =
            approval.unwrap_or_else(|| ApprovalRule::try_decide(metadata_needs_approval));
        let origins = self.origins;
        let credentials = Arc::clone(&callers);
        let server = server
            .credentials(credentials)
            .approval(approval)
            .bind_tools_to_person(true)
            .explain_errors(move |error| consent::explain(&name, &origins, error))
            // The text of an error can have the link for a consent.
            .traces_sensitive_data(false)
            .build()?;
        Ok(FoundryToolbox { server, callers })
    }
}
