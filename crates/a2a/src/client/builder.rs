//! The settings of an agent on another machine.

use std::sync::Arc;
use std::time::Duration;

use a2a::AgentCard;
use a2a_client::middleware::CallInterceptor;
use a2a_client::{A2AClient, Transport, TransportFactory};
use agent_framework_agent::Providers;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentInfo, ContextProvider, Settings, share};
use uuid::Uuid;

use super::agent::{A2AAgent, Parts};
use super::connect::{Ways, discover, http_client};
use super::forward::Forwarded;
use super::hosts::CardRules;
use super::request::Client;

/// How long the HTTP client of an agent waits. `None` waits without a limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// For a connection.
    pub connect: Option<Duration>,
    /// For the next bytes of an answer. A long task that sends something from time to time is fine.
    pub read: Option<Duration>,
}

impl Default for Timeouts {
    /// 10 seconds for a connection, and 60 seconds for the next bytes.
    fn default() -> Self {
        Self {
            connect: Some(Duration::from_secs(10)),
            read: Some(Duration::from_secs(60)),
        }
    }
}

impl From<Duration> for Timeouts {
    /// The same limit for both.
    fn from(limit: Duration) -> Self {
        Self {
            connect: Some(limit),
            read: Some(limit),
        }
    }
}

/// The settings of an [`A2AAgent`]. It needs a card, an address or a client.
#[derive(Default)]
#[must_use = "a builder makes nothing before `build`"]
pub struct A2AAgentBuilder {
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    card: Option<AgentCard>,
    discover: Option<String>,
    rules: CardRules,
    url: Option<String>,
    client: Option<Client>,
    http: Option<reqwest::Client>,
    timeouts: Timeouts,
    bindings: Option<Vec<String>>,
    factories: Vec<Arc<dyn TransportFactory>>,
    interceptors: Vec<Arc<dyn CallInterceptor>>,
    providers: Vec<Arc<dyn ContextProvider>>,
    forwarded: Forwarded,
}

impl A2AAgentBuilder {
    /// The id of the agent in this program. Without one it gets a new one.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The name. Without one it has the name in the card.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// What the agent is for. Without a text it has the one in the card.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The card of the other agent. It decides where the messages go: see [`allowed_hosts`](Self::allowed_hosts).
    pub fn card(mut self, card: AgentCard) -> Self {
        self.card = Some(card);
        self
    }

    /// Reads the card from this server, at `/.well-known/agent-card.json`. The same rules count for its addresses.
    pub fn discover(mut self, base_url: impl Into<String>) -> Self {
        self.discover = Some(base_url.into());
        self
    }

    /// The hosts that a card may name, for example `agents.example` or `agents.example:8443`. An entry without a port is for all
    /// ports. Use it when the card comes from somebody whom you do not trust, or when the requests have credentials.
    ///
    /// Without a list each host is good. An empty list allows none.
    pub fn allowed_hosts<H: Into<String>>(mut self, hosts: impl IntoIterator<Item = H>) -> Self {
        self.rules.hosts = Some(hosts.into_iter().map(Into::into).collect());
        self
    }

    /// Accepts addresses with `http` in a card too. Without it only `https` is good.
    pub fn allow_http_in_card(mut self) -> Self {
        self.rules.allow_http = true;
        self
    }

    /// The address of the other agent, when there is no card.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// A client of the program. Then nothing else is opened: the settings of connections do not count.
    pub fn client(mut self, client: A2AClient<Box<dyn Transport>>) -> Self {
        self.client = Some(client);
        self
    }

    /// The HTTP client. Its own limits, cookies and redirects count, not [`timeouts`](Self::timeouts).
    ///
    /// The ready one keeps no cookies and follows no redirects.
    ///
    /// The type is a part of this interface: a new major version of `reqwest` comes only with a new version of this package that can
    /// break your code. Take the client from [`agent_framework_a2a::reqwest`](crate::reqwest), then the versions always fit.
    pub fn http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    /// The limits of the ready HTTP client.
    pub fn timeouts(mut self, timeouts: impl Into<Timeouts>) -> Self {
        self.timeouts = timeouts.into();
        self
    }

    /// Code around each call, for example [`AuthInterceptor`](a2a_client::auth::AuthInterceptor) for credentials.
    pub fn interceptor(mut self, interceptor: impl CallInterceptor + 'static) -> Self {
        self.interceptors.push(Arc::new(interceptor));
        self
    }

    /// The kinds of connection that may be used: `JSONRPC`, `HTTP+JSON`, or the name of a kind that
    /// [`connect_with`](Self::connect_with) adds.
    ///
    /// Without a list an address gets `JSONRPC`, and a card can name both.
    pub fn bindings<B: Into<String>>(mut self, bindings: impl IntoIterator<Item = B>) -> Self {
        self.bindings = Some(bindings.into_iter().map(Into::into).collect());
        self
    }

    /// Adds a kind of connection, for example gRPC.
    pub fn connect_with(mut self, factory: impl TransportFactory + 'static) -> Self {
        self.factories.push(Arc::new(factory));
        self
    }

    /// Adds a context provider. It sees the input and the answer. Messages, instructions and tools that it adds do not go to the other
    /// agent.
    pub fn context_provider(mut self, provider: impl ContextProvider + 'static) -> Self {
        self.providers.push(share(provider, |it| it));
        self
    }

    /// Sends the JSON values of a run with these names to the other agent, for its tools. Without names no value leaves the program.
    ///
    /// The other agent decides which names it accepts. A whole number must fit into 53 bits.
    pub fn forward_tool_values<N: Into<String>>(
        mut self,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let names = names.into_iter().map(Into::into);
        self.forwarded.tool_values.extend(names);
        self
    }

    /// The same as [`forward_tool_values`](Self::forward_tool_values), for the model client of the other agent.
    pub fn forward_client_values<N: Into<String>>(
        mut self,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let names = names.into_iter().map(Into::into);
        self.forwarded.client_values.extend(names);
        self
    }

    /// Connects to the other agent. Over HTTP nothing is sent yet, except to read a card.
    ///
    /// # Errors
    ///
    /// - There is no card, no address and no client.
    /// - The rules allow no address of the card, or a rule is not a host.
    /// - No kind of connection fits.
    /// - Two context providers have the same id.
    pub async fn build(self) -> Result<A2AAgent> {
        let providers = Providers::new(self.providers)?;
        let http = |given: Option<reqwest::Client>| match given {
            Some(http) => Ok(http),
            None => http_client(self.timeouts, &Settings::default()),
        };
        let mut http_client = self.http;
        let mut card = self.card;
        if let Some(base_url) = &self.discover {
            let ready = http(http_client.take())?;
            card = Some(discover(base_url, &ready).await?);
            http_client = Some(ready);
        }
        let is_own = self.client.is_some();
        let client = if let Some(client) = self.client {
            client
        } else {
            card = card.map(|card| self.rules.apply(card)).transpose()?;
            let ways = Ways {
                http: http(http_client)?,
                bindings: self.bindings,
                factories: self.factories,
                interceptors: self.interceptors,
            };
            ways.connect(card.as_ref(), self.url.as_deref()).await?
        };
        let of_card =
            |read: fn(&AgentCard) -> &String| card.as_ref().map(|card| read(card).clone());
        let name = self.name.or_else(|| of_card(|card| &card.name));
        let description = self
            .description
            .or_else(|| of_card(|card| &card.description));
        let id = self.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let streams = |card: &AgentCard| card.capabilities.streaming == Some(true);
        Ok(A2AAgent(Arc::new(Parts {
            info: AgentInfo {
                id: id.into(),
                name: name.map(Into::into),
                description: description.map(Into::into),
            },
            client,
            can_stream: is_own || card.as_ref().is_none_or(streams),
            card,
            providers,
            forwarded: self.forwarded,
        })))
    }
}
