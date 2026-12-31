//! Finds a way to talk to the other agent.

use std::sync::Arc;

use a2a::{A2AError, AgentCapabilities, AgentCard, AgentInterface, TRANSPORT_PROTOCOL_JSONRPC};
use a2a_client::agent_card::AgentCardResolver;
use a2a_client::jsonrpc::JsonRpcTransportFactory;
use a2a_client::middleware::CallInterceptor;
use a2a_client::rest::RestTransportFactory;
use a2a_client::{A2AClientFactory, TransportFactory};
use agent_framework_core::types::{Error, ErrorKind, Result};

use super::Timeouts;
use super::request::{Client, failed, without_keys};

/// The name of the framework in requests.
const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));

/// A client that keeps no cookies and follows no redirects: a cookie of one conversation must not reach another one, and a redirect
/// could take the credentials to another host.
pub(super) fn http_client(timeouts: Timeouts) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    if let Some(limit) = timeouts.connect {
        builder = builder.connect_timeout(limit);
    }
    if let Some(limit) = timeouts.read {
        builder = builder.read_timeout(limit);
    }
    let switch = std::env::var("AGENT_FRAMEWORK_USER_AGENT_DISABLED").unwrap_or_default();
    if !matches!(switch.to_ascii_lowercase().as_str(), "true" | "1") {
        builder = builder.user_agent(PRODUCT);
    }
    builder.build().map_err(|error| {
        let text = format!("The HTTP client cannot start: {error}");
        Error::new(ErrorKind::Agent, text).with_source(error)
    })
}

/// Reads the card at the known place of a server.
pub(super) async fn discover(base_url: &str, http: &reqwest::Client) -> Result<AgentCard> {
    let resolver = AgentCardResolver::new(Some(http.clone()));
    resolver.resolve(base_url).await.map_err(failed)
}

/// What a connection needs.
pub(super) struct Ways {
    pub http: reqwest::Client,
    /// The kinds of connection. Without a list the card chooses between the two kinds over HTTP.
    pub bindings: Option<Vec<String>>,
    /// Kinds of connection of the program.
    pub factories: Vec<Arc<dyn TransportFactory>>,
    pub interceptors: Vec<Arc<dyn CallInterceptor>>,
}

impl Ways {
    /// Connects as the card says. When nothing in the card fits, the first address gets a try with our own kinds.
    pub(super) async fn connect(
        &self,
        card: Option<&AgentCard>,
        url: Option<&str>,
    ) -> Result<Client> {
        let from_url = |url: &str| minimal_card(url, self.bindings.as_deref());
        let first = card
            .and_then(|card| card.supported_interfaces.first())
            .map(|interface| interface.url.as_str())
            .or(url)
            .filter(|url| !url.is_empty());
        let factory = self.factory();
        let opened = match (card, first) {
            (Some(card), _) => factory.create_from_card(card).await,
            (None, Some(url)) => factory.create_from_card(&from_url(url)).await,
            (None, None) => {
                let text = "Either agent_card or url must be provided";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        };
        let primary = match opened {
            Ok(client) => return Ok(client),
            Err(error) => without_keys(error),
        };
        let Some(url) = first else {
            let text = "A2A transport negotiation failed and no fallback URL is available. Give a url, or a card with at \
                        least one interface with a URL.";
            return Err(refuse(text.to_owned(), primary));
        };
        let second = factory.create_from_card(&from_url(url)).await;
        second.map_err(|fallback| {
            let fallback = without_keys(fallback);
            let text = format!(
                "A2A transport negotiation failed. Primary error: {primary}. Fallback error: {fallback}"
            );
            refuse(text, primary)
        })
    }

    fn factory(&self) -> A2AClientFactory {
        let http = || Some(self.http.clone());
        let ready: [Arc<dyn TransportFactory>; 2] = [
            Arc::new(JsonRpcTransportFactory::new(http())),
            Arc::new(RestTransportFactory::new(http())),
        ];
        // A factory of the program comes later, so it takes the place of a ready one.
        let all = ready.into_iter().chain(self.factories.iter().cloned());
        let mut builder = A2AClientFactory::builder().no_defaults();
        for factory in all {
            let is_wanted = self.bindings.as_ref().is_none_or(|bindings| {
                bindings.iter().any(|binding| binding == factory.protocol())
            });
            if is_wanted {
                builder = builder.register(factory);
            }
        }
        for interceptor in &self.interceptors {
            builder = builder.with_interceptor(Arc::clone(interceptor));
        }
        builder.build()
    }
}

/// A card for an address that has none.
fn minimal_card(url: &str, bindings: Option<&[String]>) -> AgentCard {
    let default = [TRANSPORT_PROTOCOL_JSONRPC.to_owned()];
    let bindings = bindings.unwrap_or(&default).iter();
    AgentCard {
        name: String::new(),
        description: String::new(),
        version: String::new(),
        supported_interfaces: bindings
            .map(|binding| AgentInterface::new(url, binding))
            .collect(),
        capabilities: AgentCapabilities {
            streaming: None,
            push_notifications: None,
            extensions: None,
            extended_agent_card: None,
        },
        default_input_modes: Vec::new(),
        default_output_modes: Vec::new(),
        skills: Vec::new(),
        provider: None,
        documentation_url: None,
        icon_url: None,
        security_schemes: None,
        security_requirements: None,
        signatures: None,
    }
}

fn refuse(text: String, source: A2AError) -> Error {
    Error::new(ErrorKind::Agent, text).with_source(source)
}
