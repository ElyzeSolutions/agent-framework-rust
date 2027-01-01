//! Sets up a server.

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, Error, JsonMap, Result};
use http::HeaderMap;

use super::given::GivenLink;
use super::pool::Pool;
use super::settings::{Settings, ToolsFor};
use super::{Core, McpServer, OnDemand};
use crate::credentials::Credentials;
use crate::elicitation::Elicitation;
use crate::error::wrong_setting;
use crate::link::{McpConnector, McpLink};
use crate::sdk::ProcessConnector;
#[cfg(feature = "http")]
use crate::sdk::{ConfigureHttp, HttpConnector};
use crate::trace::Trace;
use crate::{
    ApprovalRule, ExtraArguments, McpError, RemoteTool, ResultContent, Sampling, ServerCommand,
    ServerGuard, TaskOptions,
};

enum Source {
    #[cfg(feature = "http")]
    Http {
        url: String,
        configure: Option<ConfigureHttp>,
    },
    #[cfg(not(feature = "http"))]
    Http,
    Process(ServerCommand),
    Connector(Arc<dyn McpConnector>),
    Link(Arc<dyn McpLink>),
}

/// The settings of a server. [`build`](Self::build) checks them.
#[must_use = "a builder does nothing until `build`"]
pub struct McpServerBuilder {
    source: Source,
    settings: Settings,
}

impl McpServerBuilder {
    fn new(name: String, source: Source) -> Self {
        Self {
            source,
            settings: Settings::new(name),
        }
    }

    #[cfg(feature = "http")]
    pub(super) fn http(name: String, url: String) -> Self {
        let configure = None;
        Self::new(name, Source::Http { url, configure })
    }

    #[cfg(not(feature = "http"))]
    pub(super) fn http(name: String, _url: String) -> Self {
        Self::new(name, Source::Http)
    }

    pub(super) fn stdio(name: String, command: ServerCommand) -> Self {
        Self::new(name, Source::Process(command))
    }

    pub(super) fn from_connector(name: String, connector: Arc<dyn McpConnector>) -> Self {
        Self::new(name, Source::Connector(connector))
    }

    pub(super) fn from_link(name: String, link: Arc<dyn McpLink>) -> Self {
        Self::new(name, Source::Link(link))
    }

    /// What the server is for.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.settings.description = Some(description.into());
        self
    }

    /// Loads the tools of the server. The default is yes.
    pub const fn load_tools(mut self, load: bool) -> Self {
        self.settings.load_tools = load;
        self
    }

    /// Loads the prompts of the server as tools. The default is yes.
    pub const fn load_prompts(mut self, load: bool) -> Self {
        self.settings.load_prompts = load;
        self
    }

    /// Puts a text and `_` before the name of each tool. So two servers can have a tool with the same name.
    pub fn tool_name_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.settings.prefix = Some(prefix.into());
        self
    }

    /// The model sees only these tools and prompts. An empty list allows none.
    pub fn allowed_tools<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.settings.allowed = Some(names.into_iter().map(Into::into).collect());
        self
    }

    /// Which tools need the yes of a person. The default is none.
    pub fn approval(mut self, approval: impl Into<ApprovalRule>) -> Self {
        self.settings.approval = approval.into();
        self
    }

    /// How long one request may take. The default is 30 seconds. `None` is no limit.
    pub fn request_timeout(mut self, limit: impl Into<Option<Duration>>) -> Self {
        self.settings.request_timeout = limit.into();
        self
    }

    /// How long the lists may take in total: all pages, a second try after a loss, and the wait for another caller who loads them. The
    /// default is 2 minutes. `None` is no limit, only for a server that you trust.
    ///
    /// It counts for the tools and prompts together, and for a list of skills. The first connection is not a part of it: it has the
    /// [`request_timeout`](Self::request_timeout). After the limit the error has
    /// [`McpError::DiscoveryTimedOut`](crate::McpError::DiscoveryTimedOut), the old lists stay, and the next use tries again.
    pub fn discovery_timeout(mut self, limit: impl Into<Option<Duration>>) -> Self {
        self.settings.discovery_timeout = limit.into();
        self
    }

    /// The most pages of one list. The default is 100. `None` is no limit, only for a server that you trust.
    pub fn max_discovery_pages(mut self, limit: impl Into<Option<usize>>) -> Self {
        self.settings.max_pages = limit.into();
        self
    }

    /// The most entries of one list. The default is 1000. `None` is no limit, only for a server that you trust.
    pub fn max_discovery_items(mut self, limit: impl Into<Option<usize>>) -> Self {
        self.settings.max_items = limit.into();
        self
    }

    /// What the model gets of a result with structured content. The default is the structured content in place of the text.
    pub const fn result_content(mut self, content: ResultContent) -> Self {
        self.settings.result_content = content;
        self
    }

    /// Makes the contents for the model from a result with a function of the program. The result is JSON of the protocol.
    pub fn parse_result(
        mut self,
        parse: impl Fn(&JsonMap) -> Result<Vec<Content>> + Send + Sync + 'static,
    ) -> Self {
        self.settings.parse_result = Some(Arc::new(parse));
        self
    }

    /// Makes the text for the model from a filled prompt with a function of the program. The prompt is JSON of the protocol.
    pub fn parse_prompt(
        mut self,
        parse: impl Fn(&JsonMap) -> Result<String> + Send + Sync + 'static,
    ) -> Self {
        self.settings.parse_prompt = Some(Arc::new(parse));
        self
    }

    /// The most bytes of a result that the program gets beside the text for the model, see [`HOST_PAYLOAD`](crate::HOST_PAYLOAD).
    /// All results of one run together have the same limit. The default is 1 MiB. `None` is no limit.
    pub fn max_host_payload_bytes(mut self, limit: impl Into<Option<usize>>) -> Self {
        self.settings.max_host_payload_bytes = limit.into();
        self
    }

    /// The most bytes of one answer of the server, and of all pages of a list together. A larger one is an error, and nobody reads it to
    /// its end. The default is 16 MiB.
    pub const fn max_response_bytes(mut self, limit: NonZeroUsize) -> Self {
        self.settings.max_response_bytes = limit;
        self
    }

    /// The most characters of text of one result, one prompt or one error for the model. The rest is cut, with a note. The default is no
    /// limit.
    pub fn max_result_chars(mut self, limit: impl Into<Option<NonZeroUsize>>) -> Self {
        self.settings.max_result_chars = limit.into();
        self
    }

    /// Arguments that may go to the server although its tools do not declare them.
    pub fn extra_arguments(mut self, arguments: ExtraArguments) -> Self {
        self.settings.arguments.extra = arguments;
        self
    }

    /// The JSON values of the program that a tool gets when it declares an argument with the same name. The default is none, and a
    /// second call adds names.
    ///
    /// **Not for values that decide rights**, for example a tenant, a customer or a role. The model sees the argument, and a value that it
    /// gives takes the place of the one of the program. A text that the model reads can make it do that. Use
    /// [`force_values`](Self::force_values) for them.
    ///
    /// The server chooses the names in its schema. So never give the name of a value that is not for this server, for example of a
    /// token for another one.
    pub fn forward_values<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        let names = names.into_iter().map(Into::into);
        self.settings.arguments.forwarded.extend(names);
        self
    }

    /// The JSON values that only the program gives, for example the tenant of the person. A tool or a prompt gets them when it declares an
    /// argument with the same name. The default is none, and a second call adds names.
    ///
    /// A value of the model for such an argument is replaced. When the run has no value, or `null`, the call is an error and nothing goes
    /// to the server. For a name that is in [`extra_arguments`](Self::extra_arguments) too, the same is true for tools that do not
    /// declare it. A name that is in [`forward_values`](Self::forward_values) too follows the rule here.
    ///
    /// The model still sees the argument in the schema. A person who approves the call sees the name of the argument and the text
    /// [`SET_BY_THE_PROGRAM`](agent_framework_core::types::SET_BY_THE_PROGRAM), not the value: it can be private. The server gets the value as an argument, so it is only as safe as the way to the server.
    pub fn force_values<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        let names = names.into_iter().map(Into::into);
        self.settings.arguments.forced.extend(names);
        self
    }

    /// The same as [`force_values`](Self::force_values) for one argument, with a value that is the same in each call. A value of the run
    /// with this name does not count.
    pub fn force_value(
        mut self,
        name: impl Into<String>,
        value: impl Into<serde_json::Value>,
    ) -> Self {
        let name = name.into();
        let rules = &mut self.settings.arguments;
        rules.fixed.insert(name.clone(), value.into());
        rules.forced.insert(name);
        self
    }

    /// The names of [`force_values`](Self::force_values) and [`force_value`](Self::force_value), in order. A tool gets a value for each
    /// one that it declares.
    pub fn forced_values(&self) -> impl Iterator<Item = &str> {
        self.settings.arguments.forced_names()
    }

    /// Lets the server ask for messages of a model.
    pub fn sampling(mut self, sampling: Sampling) -> Self {
        self.settings.sampling = Some(sampling);
        self
    }

    /// Lets the server ask the person something: the fields of a form, or to open an address. Without it the server gets a no.
    pub fn elicitation(mut self, elicitation: Elicitation) -> Self {
        self.settings.elicitation = Some(elicitation);
        self
    }

    /// The model loads the tools that it needs. This is for a server with many tools.
    pub fn on_demand(mut self, settings: OnDemand) -> Self {
        self.settings.on_demand = Some(settings);
        self
    }

    /// Gives the headers of the person for each call.
    pub fn credentials(mut self, credentials: Arc<dyn Credentials>) -> Self {
        self.settings.credentials = Some(credentials);
        self
    }

    /// Headers for all persons. A header of the credentials with the same name wins.
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.settings.headers = headers;
        self
    }

    /// Changes the HTTP client, for example its proxy. The rules for redirects of this crate stay. It needs the feature
    /// `http`, which is on by default.
    #[cfg(feature = "http")]
    pub fn configure_http(
        mut self,
        configure: impl Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder + Send + Sync + 'static,
    ) -> Self {
        if let Source::Http { configure: old, .. } = &mut self.source {
            *old = Some(Arc::new(configure));
        }
        self
    }

    /// How to follow a call that the server runs as a task. `None`: the server gets no offer to do that.
    pub fn tasks(mut self, options: impl Into<Option<TaskOptions>>) -> Self {
        self.settings.tasks = options.into();
        self
    }

    /// Changes each new tool, for example puts it into a group or defers it. It sees what the server said about the tool.
    pub fn adapt(
        mut self,
        adapt: impl Fn(&RemoteTool, Tool) -> Tool + Send + Sync + 'static,
    ) -> Self {
        self.settings.adapt = Some(Arc::new(adapt));
        self
    }

    /// Looks at each tool and each answer before the model gets them, for example to give them security labels.
    pub fn guard(mut self, guard: Arc<dyn ServerGuard>) -> Self {
        self.settings.guard = Some(guard);
        self
    }

    /// Gives an error of the program in place of one of the server, for example when its text has a link that no log may have.
    /// `None` keeps the usual error.
    ///
    /// When a tool of a run fails with an error of the kind [`UserInputRequired`](agent_framework_core::types::ErrorKind) that has a
    /// `Vec<Content>` as its detail, the run asks the person with these contents.
    pub fn explain_errors(
        mut self,
        explain: impl Fn(&McpError) -> Option<Error> + Send + Sync + 'static,
    ) -> Self {
        self.settings.explain = Some(Arc::new(explain));
        self
    }

    /// Refuses a call of a tool that the server listed for another person, see [`CallHeaders::principal`](crate::CallHeaders). The
    /// default is no: then the tool works with the sign-in of the person who calls it.
    pub const fn bind_tools_to_person(mut self, bind: bool) -> Self {
        self.settings.tools_for = if bind {
            ToolsFor::OnePerson
        } else {
            ToolsFor::Everybody
        };
        self
    }

    /// Gives the trace context of now as pairs of a key and a text, for example `traceparent`. It goes to the server with each call.
    ///
    /// Without this function, the server gets the place of the span of the call when the telemetry of the run knows it. The crate
    /// `agent-framework-rust-opentelemetry` does.
    pub fn trace_context(
        mut self,
        context: impl Fn() -> Vec<(String, String)> + Send + Sync + 'static,
    ) -> Self {
        self.settings.trace_context = Some(Arc::new(context));
        self
    }

    /// Puts the texts of errors into spans and logs. They can have private data, so the default is no.
    pub const fn traces_sensitive_data(mut self, allow: bool) -> Self {
        self.settings.shows_text = allow;
        self
    }

    /// Asks the server for the lines of its log from this level, for example `warning`.
    pub fn log_level(mut self, level: impl Into<String>) -> Self {
        self.settings.log_level = Some(level.into());
        self
    }

    /// Names this version of the protocol when a connection opens, for example `2025-11-25`. Without it, the newest version is tried first,
    /// and then the handshake of the older ones.
    ///
    /// Before 2026-07-28, a server can answer with another version that this crate knows, and the connection uses that one.
    /// [`facts`](McpServer::facts) has the version of the open connection. Use it for a server that says different things in different
    /// versions, for example when somebody reviewed its tools.
    pub fn protocol_version(mut self, version: impl Into<String>) -> Self {
        self.settings.protocol_version = Some(version.into());
        self
    }

    /// The most persons with an open connection. The one that waits longest is closed. The default is 64.
    pub const fn max_people(mut self, limit: NonZeroUsize) -> Self {
        self.settings.max_people = limit;
        self
    }

    /// Checks the settings. It does not connect.
    ///
    /// # Errors
    ///
    /// A setting has a wrong value, or two settings do not go together.
    pub fn build(self) -> Result<McpServer> {
        let mut settings = self.settings;
        settings.check()?;
        let has_headers = settings.credentials.is_some() || !settings.headers.is_empty();
        if has_headers && matches!(self.source, Source::Process(_) | Source::Link(_)) {
            let text =
                "Headers and credentials need a server over HTTP or a connector of the program.";
            return Err(wrong_setting(text));
        }
        if let Some(warning) = settings.approval.warning() {
            // Safe in a log: `warning` is a text of this crate.
            tracing::warn!(server = settings.name, "{warning}");
        }
        let has_given_link = matches!(self.source, Source::Link(_));
        if has_given_link && settings.sampling.take().is_some() {
            tracing::warn!(
                server = settings.name,
                "sampling options are ignored for a caller-owned connection"
            );
        }
        if has_given_link && settings.elicitation.take().is_some() {
            tracing::warn!(
                server = settings.name,
                "elicitation options are ignored for a caller-owned connection"
            );
        }
        let connector: Arc<dyn McpConnector> = match self.source {
            #[cfg(feature = "http")]
            Source::Http { url, configure } => {
                Arc::new(HttpConnector::new(&url, configure.as_ref())?)
            }
            #[cfg(not(feature = "http"))]
            Source::Http => {
                let text = "The feature `http` is off, so the server needs a connector.";
                return Err(wrong_setting(text));
            }
            Source::Process(command) => Arc::new(ProcessConnector::new(command)),
            Source::Connector(connector) => connector,
            Source::Link(link) => Arc::new(GivenLink::new(link)),
        };
        Ok(McpServer::new(Core {
            trace: Trace::new(connector.target().clone(), settings.shows_text),
            settings,
            connector,
            has_given_link,
            pool: Pool::default(),
            is_abandoned: AtomicBool::new(false),
            last_generation: AtomicU64::new(0),
        }))
    }
}
