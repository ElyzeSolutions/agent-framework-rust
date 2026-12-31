//! Which pages a person can be sent to for a consent.

use std::net::Ipv6Addr;

use agent_framework_core::types::Result;
use http::uri::Authority;

use crate::consent::is_safe;
use crate::project::wrong;

/// The places of the pages for a consent that a program shows to a person. A link to another place is never shown.
///
/// Each link must also be an `https` address with a host that a person can see. That holds for [`any`](Self::any) too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentOrigins(Option<Vec<Origin>>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    /// In small letters. With a point at the start it is the end of the host.
    host: String,
    port: u16,
}

/// The places that Foundry uses.
const KNOWN: [&str; 2] = [".consent.azure-apihub.net", ".consent.azure-apim.net"];

impl Default for ConsentOrigins {
    /// [`known`](Self::known).
    fn default() -> Self {
        Self::known()
    }
}

impl ConsentOrigins {
    /// The places that Foundry uses: `https://*.consent.azure-apihub.net` and `https://*.consent.azure-apim.net`.
    #[must_use]
    pub fn known() -> Self {
        let origin = |host: &str| Origin {
            host: host.to_owned(),
            port: 443,
        };
        Self(Some(KNOWN.map(origin).to_vec()))
    }

    /// Each `https` address.
    #[must_use]
    pub const fn any() -> Self {
        Self(None)
    }

    /// Only these places, for example `https://login.example.com` or `https://*.example.com`. An empty list allows none.
    ///
    /// # Errors
    ///
    /// An entry is no `https` origin, has a path, or allows a complete top-level domain.
    pub fn only<O: AsRef<str>>(origins: impl IntoIterator<Item = O>) -> Result<Self> {
        let origins = origins.into_iter();
        let origins: Result<_> = origins.map(|origin| entry(origin.as_ref())).collect();
        Ok(Self(Some(origins?)))
    }

    /// True when a person can be sent to this link.
    #[must_use]
    pub fn allows(&self, link: &str) -> bool {
        let Some((found, _)) = origin(link) else {
            return false;
        };
        let Some(allowed) = &self.0 else {
            return true;
        };
        allowed.iter().any(|one| {
            let is_host = if one.host.starts_with('.') {
                found.host.len() > one.host.len() && found.host.ends_with(&one.host)
            } else {
                found.host == one.host
            };
            is_host && found.port == one.port
        })
    }
}

fn entry(text: &str) -> Result<Origin> {
    const ALL: &str = "https://*.";
    let end = text.strip_prefix(ALL);
    let plain = end.map_or_else(|| text.to_owned(), |end| format!("https://{end}"));
    let Some((mut found, "" | "/")) = origin(&plain) else {
        return Err(wrong(
            "An origin for consents must be an absolute HTTPS URL without a user, a path, a query or a fragment.",
        ));
    };
    if end.is_some() {
        // A pattern must name a domain of somebody, never only an ending such as `com`.
        if found.host.starts_with('[') || !found.host.trim_matches('.').contains('.') {
            return Err(wrong(
                "A wildcard origin for consents must be 'https://*.<domain>' with at least two labels.",
            ));
        }
        found.host.insert(0, '.');
    }
    Ok(found)
}

/// The origin of a safe link, and what comes after it.
fn origin(link: &str) -> Option<(Origin, &str)> {
    if !is_safe(link) {
        return None;
    }
    let (_, rest) = link.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, rest) = rest.split_at_checked(end)?;
    // An empty port is the usual one, as in a browser.
    let authority = authority.strip_suffix(':').unwrap_or(authority);
    let port = authority.parse::<Authority>().ok()?;
    let host = port.host().to_ascii_lowercase();
    let has_port = authority.len() > port.host().len();
    let port = if has_port { port.port_u16()? } else { 443 };
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "._~-".contains(letter);
    let address = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    let is_host = match address {
        Some(address) => address.parse::<Ipv6Addr>().is_ok(),
        None => host.chars().all(is_plain),
    };
    is_host.then_some((Origin { host, port }, rest))
}
