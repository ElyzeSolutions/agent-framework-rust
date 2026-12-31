//! The address of a service without its secrets.

use http::Uri;

/// Where a service is. User, password, path and query are not in it, because they can hold a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// Scheme, host and port, for example `https://example.com:8443`.
    pub url: String,
    /// The host. An address of IP version 6 has no brackets.
    pub host: String,
    /// The port, or the usual one of the scheme.
    pub port: u16,
}

impl Origin {
    /// Reads an address with `http` or `https`. Any other text gives nothing.
    #[must_use]
    pub fn of(address: &str) -> Option<Self> {
        let address: Uri = address.trim().parse().ok()?;
        let scheme = address.scheme_str()?;
        let usual = match scheme {
            "https" => 443,
            "http" => 80,
            _ => return None,
        };
        let host = address.host().filter(|host| !host.is_empty())?;
        let given = address.port_u16();
        let port = given.map_or_else(String::new, |port| format!(":{port}"));
        Some(Self {
            url: format!("{scheme}://{host}{port}"),
            host: host.trim_matches(['[', ']']).to_owned(),
            port: given.unwrap_or(usual),
        })
    }
}

/// The address of a service for a span: without user, password, query and a `/` at the end. A text that is no address stays out.
#[must_use]
pub fn without_secrets(address: &str) -> Option<String> {
    let origin = Origin::of(address)?;
    let address: Uri = address.trim().parse().ok()?;
    Some(origin.url + address.path().trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_has_no_secret() {
        let origin = Origin::of("https://me:pw@Example.com:8443/token/abc?code=key").unwrap();
        assert_eq!(origin.url, "https://Example.com:8443");
        assert_eq!((origin.host.as_str(), origin.port), ("Example.com", 8443));
        let origin = Origin::of("http://[::1]/mcp").unwrap();
        assert_eq!((origin.host.as_str(), origin.port), ("::1", 80));
        for bad in ["", "ftp://a.b", "example.com", "https://a b", "stdio"] {
            assert_eq!(Origin::of(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_address_keeps_only_its_path() {
        let address = |text| without_secrets(text);
        let expected = Some("https://a.b/openai/v1".to_owned());
        assert_eq!(address("https://me:pw@a.b/openai/v1?key=1"), expected);
        assert_eq!(address("https://a.b"), Some("https://a.b".to_owned()));
        assert_eq!(address("https://a.b/"), Some("https://a.b".to_owned()));
    }
}
