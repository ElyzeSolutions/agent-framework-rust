//! Where a card may send requests.

use std::collections::HashSet;

use a2a::AgentCard;
use agent_framework_core::types::{Error, ErrorKind, Result};
use reqwest::Url;

/// The rules for the addresses in a card.
///
/// Somebody else wrote the card, and it decides who gets the messages and the credentials.
#[derive(Debug, Clone, Default)]
pub(super) struct CardRules {
    /// The hosts. Without a list each host is good; an empty list allows none.
    pub hosts: Option<Vec<String>>,
    /// Addresses with `http` are good too.
    pub allow_http: bool,
}

impl CardRules {
    /// The card with only the interfaces that the rules allow.
    pub(super) fn apply(&self, mut card: AgentCard) -> Result<AgentCard> {
        let hosts = self.hosts.as_deref().map(Hosts::read).transpose()?;
        let had_any = !card.supported_interfaces.is_empty();
        card.supported_interfaces.retain(|interface| {
            let Ok(url) = Url::parse(&interface.url) else {
                return false;
            };
            let is_safe = url.scheme() == "https" || self.allow_http && url.scheme() == "http";
            is_safe && hosts.as_ref().is_none_or(|hosts| hosts.contain(&url))
        });
        if had_any && card.supported_interfaces.is_empty() {
            let text = "None of the addresses listed in the agent card are allowed. Addresses must be absolute and use https. \
                        Use `allow_http_in_card` to accept http addresses, and check the allowed hosts if there is a list.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(card)
    }
}

/// Hosts, each with its port or for all ports.
struct Hosts(HashSet<(String, Option<u16>)>);

impl Hosts {
    fn read(entries: &[String]) -> Result<Self> {
        let read = |entry: &String| {
            read_entry(entry).ok_or_else(|| {
                let text = "Allowed hosts must be DNS names or IP literals with an optional port from 1 to 65535, without \
                            schemes, paths, or wildcards. IPv6 literals with a port must be bracketed.";
                Error::new(ErrorKind::InvalidValue, text)
            })
        };
        entries.iter().map(read).collect::<Result<_>>().map(Self)
    }

    fn contain(&self, url: &Url) -> bool {
        let Some(host) = url.host_str().map(without_dot) else {
            return false;
        };
        let port = url.port_or_known_default();
        self.0.contains(&(host.clone(), None)) || self.0.contains(&(host, port))
    }
}

fn read_entry(entry: &str) -> Option<(String, Option<u16>)> {
    let (host, port) = match entry.rsplit_once(':') {
        _ if entry.ends_with(']') => (entry, None),
        // An address of IPv6 without brackets has many colons and no port.
        Some((host, port)) if host.starts_with('[') || !host.contains(':') => {
            let is_number = port.bytes().all(|letter| letter.is_ascii_digit());
            let port = port.parse::<u16>().ok().filter(|port| *port > 0);
            (host, Some(port.filter(|_| is_number)?))
        }
        _ => (entry, None),
    };
    let is_name = |letter: char| letter.is_alphanumeric() || "-_.:[]".contains(letter);
    if host.is_empty() || !host.chars().all(is_name) {
        return None;
    }
    let address = if host.contains(':') && !host.starts_with('[') {
        format!("https://[{host}]/")
    } else {
        format!("https://{host}/")
    };
    let url = Url::parse(&address).ok()?;
    // The parser must see the whole text as the host, and nothing else.
    let is_host = url.path() == "/" && url.port().is_none();
    let host = url.host_str().filter(|_| is_host)?;
    Some((without_dot(host), port))
}

/// A name with a dot at the end is the same host.
fn without_dot(host: &str) -> String {
    host.trim_end_matches('.').to_owned()
}
