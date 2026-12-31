//! The name of the framework in the header `User-Agent`.

use std::sync::PoisonError;

use http::header::USER_AGENT;
use http::{HeaderMap, HeaderValue};

use super::usage::{is_approved, is_true};
use super::{feature_token, process, with_token};
use crate::Settings;

/// The variable that takes the framework out of the headers, with the value `true` or `1`.
pub const USER_AGENT_DISABLED: &str = "AGENT_FRAMEWORK_USER_AGENT_DISABLED";

/// The name and the version of the framework.
pub const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));

/// A header with the version alone, and its value.
const VERSION_HEADER: (&str, &str) = (
    "agent-framework-version",
    concat!("rust/", env!("CARGO_PKG_VERSION")),
);

/// The service that hosts agents sets this variable.
const HOSTING: &str = "FOUNDRY_HOSTING_ENVIRONMENT";
const HOSTED_PREFIX: &str = "foundry-hosting";

/// Puts a name before the one of the framework, in all clients that are made later. A host of agents says so that it is there.
///
/// An empty name does nothing. A name that cannot be in a header is left out, and the log has a warning.
pub fn add_user_agent_prefix(prefix: &str) {
    if prefix.is_empty() {
        return;
    }
    if !prefix.bytes().all(|byte| byte.is_ascii_graphic()) {
        tracing::warn!("A name for the User-Agent has a letter that a header cannot have.");
        return;
    }
    process::current(|process| {
        let prefixes = process.prefixes.lock();
        let mut prefixes = prefixes.unwrap_or_else(PoisonError::into_inner);
        prefixes.insert(prefix.to_owned());
    });
}

/// What the requests of one client say about the framework.
///
/// ```
/// use agent_framework_core::telemetry::UserAgent;
/// use agent_framework_core::{Environment, Settings};
///
/// let settings = Settings::new("").with_environment(Environment::empty());
/// let agent = UserAgent::new(&settings);
/// let mut headers = http::HeaderMap::new();
/// headers.insert("user-agent", "my-program/1.0".parse().unwrap());
/// agent.add_to(&mut headers);
/// let value = headers["user-agent"].to_str().unwrap();
/// assert!(value.starts_with("agent-framework-rust/") && value.ends_with(" my-program/1.0"));
/// ```
#[derive(Debug, Clone)]
pub struct UserAgent {
    /// `None` when the settings turn it off.
    product: Option<String>,
    /// The service may get the token of the used features.
    gets_token: bool,
    settings: Settings,
}

impl UserAgent {
    /// Reads the switch and the names of the hosts.
    #[must_use]
    pub fn new(settings: &Settings) -> Self {
        let mut prefixes = process::current(|process| {
            let prefixes = process.prefixes.lock();
            prefixes.unwrap_or_else(PoisonError::into_inner).clone()
        });
        // The switches of the token are read again for each request, with the empty prefix of these names.
        let settings = settings.with_prefix("");
        if settings.text(HOSTING).is_some() {
            prefixes.insert(HOSTED_PREFIX.to_owned());
        }
        let is_on = !is_true(&settings, USER_AGENT_DISABLED);
        let product = is_on.then(|| {
            let names = prefixes.iter().map(String::as_str);
            names.chain([PRODUCT]).collect::<Vec<_>>().join("/")
        });
        Self {
            product,
            gets_token: false,
            settings,
        }
    }

    /// Lets the service at `address` see the token of the used features, when it is an `https` address at one of `hosts`.
    #[must_use]
    pub fn for_service(mut self, address: &str, hosts: &[&str]) -> Self {
        self.gets_token = is_approved(address, hosts);
        self
    }

    /// The text of the framework. `None` when the settings turn it off.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.product.as_deref()
    }

    /// The name and the value of a header with the version alone. `None` when the settings turn it off.
    #[must_use]
    pub fn version_header(&self) -> Option<(&'static str, &'static str)> {
        self.product.is_some().then_some(VERSION_HEADER)
    }

    /// Names the framework in the headers that a client adds to each request: [`add_to`](Self::add_to) and
    /// [`version_header`](Self::version_header).
    pub fn name_client(&self, headers: &mut HeaderMap) {
        self.add_to(headers);
        if let Some((name, value)) = self.version_header() {
            headers.insert(name, HeaderValue::from_static(value));
        }
    }

    /// Writes the name of the framework before the name of the program, or alone.
    pub fn add_to(&self, headers: &mut HeaderMap) {
        let Some(product) = &self.product else {
            return;
        };
        let own = headers.get(USER_AGENT).map(HeaderValue::as_bytes);
        let mut all = product.as_bytes().to_vec();
        if let Some(own) = own {
            all.push(b' ');
            all.extend_from_slice(own);
        }
        // The prefixes were checked, and the rest was in a header before.
        if let Ok(value) = HeaderValue::from_bytes(&all) {
            headers.insert(USER_AGENT, value);
        }
    }

    /// Writes the current token of the used features. An old one never goes out, and a service that may not see the token gets none.
    ///
    /// Call it for each request, because a process can use more features between two of them.
    pub fn stamp(&self, headers: &mut HeaderMap) {
        let agent = headers.get(USER_AGENT).map(HeaderValue::to_str);
        // A text that is not ASCII is not ours, and has no token.
        let Some(Ok(agent)) = agent else {
            return;
        };
        let may_have = self.gets_token && self.product.is_some();
        let token = may_have.then(|| feature_token(&self.settings)).flatten();
        let stamped = with_token(agent, token.as_deref());
        if stamped == agent {
            return;
        }
        match HeaderValue::from_str(&stamped) {
            Ok(value) if !stamped.is_empty() => {
                headers.insert(USER_AGENT, value);
            }
            _ => {
                headers.remove(USER_AGENT);
            }
        }
    }
}
