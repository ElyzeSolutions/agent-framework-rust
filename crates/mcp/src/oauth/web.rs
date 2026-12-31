//! The requests of a sign-in. The addresses are of other servers, so each one is checked first.

use std::net::IpAddr;
use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result as FrameworkResult};
use http::{StatusCode, header};
use reqwest::redirect::Policy;
use reqwest::{RequestBuilder, Response, Url};
use serde_json::Value;

use super::problem::{SignInProblem, Stop};
use crate::error::wrong_setting;
use crate::sdk::ConfigureHttp;

/// The most bytes of one answer. The largest metadata of a known server has about 10 KB.
const MAX_BYTES: usize = 256 * 1024;
/// The longest address that a server can give.
const MAX_ADDRESS: usize = 8 * 1024;
/// The time for one request.
const TIME_LIMIT: Duration = Duration::from_secs(30);

pub(super) struct Web {
    pub(super) client: reqwest::Client,
    /// The address of the MCP server.
    pub(super) server: Url,
    /// The MCP server is on this computer or in a private network, so its authorization server can be there too.
    is_inside: bool,
}

/// Where a host is, as far as its text says it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    ThisComputer,
    PrivateNetwork,
    Open,
}

impl Web {
    pub(super) fn new(server: &str, configure: Option<&ConfigureHttp>) -> FrameworkResult<Self> {
        // Without the address: it can hold a secret.
        let mut server = Url::parse(server)
            .map_err(|error| wrong_setting(format!("The MCP server URL is not valid: {error}.")))?;
        if !matches!(server.scheme(), "http" | "https") || server.host_str().is_none() {
            return Err(wrong_setting(
                "The MCP server URL must have the scheme http or https, and a host.",
            ));
        }
        server.set_fragment(None);
        let mut builder = reqwest::Client::builder().timeout(TIME_LIMIT);
        if let Some(configure) = configure {
            builder = configure(builder);
        }
        // Set last. A redirect could go to an address that nobody checked, with a code or a secret.
        let client = builder
            .redirect(Policy::none())
            .build()
            .map_err(|error| wrong_setting(format!("The HTTP client cannot be built: {error}")))?;
        Ok(Self {
            is_inside: reach(&server) != Reach::Open,
            client,
            server,
        })
    }

    /// Reads an address that a server gave. `None`: a request or a person must not go there.
    ///
    /// A name of a host can still lead into a private network. Only the program can know the names that it trusts.
    pub(super) fn address(&self, text: &str) -> Option<Url> {
        if text.len() > MAX_ADDRESS {
            return None;
        }
        let url = Url::parse(text).ok()?;
        let reach = reach(&url);
        let is_safe = match url.scheme() {
            "https" => self.is_inside || reach == Reach::Open,
            "http" => self.is_inside && reach == Reach::ThisComputer,
            _ => false,
        };
        let is_plain =
            url.username().is_empty() && url.password().is_none() && url.fragment().is_none();
        (is_safe && is_plain).then_some(url)
    }

    /// The same for metadata of the MCP server. It can be next to the server in each case, because the program chose that place.
    pub(super) fn address_of_metadata(&self, text: &str) -> Option<Url> {
        self.address(text).or_else(|| {
            let url = Url::parse(text).ok()?;
            (url.origin() == self.server.origin()).then_some(url)
        })
    }

    /// Reads metadata. `None`: there is none at this address.
    pub(super) async fn metadata(&self, url: Url) -> Result<Option<JsonMap>, Stop> {
        let version = rmcp::model::ProtocolVersion::LATEST;
        let request = self.client.get(url);
        let request = request.header("mcp-protocol-version", version.as_str());
        let (status, body) = self.send(request).await?;
        Ok(body.filter(|_| status == StatusCode::OK))
    }

    /// Sends a request and reads the JSON object of the answer.
    pub(super) async fn send(
        &self,
        request: RequestBuilder,
    ) -> Result<(StatusCode, Option<JsonMap>), Stop> {
        let request = request.header(header::ACCEPT, "application/json");
        // The error of the client can have the address and is not kept.
        let response = request.send().await;
        let response = response.map_err(|_| SignInProblem::NotReachable)?;
        let status = response.status();
        if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
            return Err(SignInProblem::Unavailable.into());
        }
        Ok((status, body(response).await?))
    }
}

/// `None`: it is not a JSON object, or it is too long.
async fn body(mut response: Response) -> Result<Option<JsonMap>, Stop> {
    let mut bytes = Vec::new();
    loop {
        let part = response.chunk().await;
        let Some(part) = part.map_err(|_| SignInProblem::NotReachable)? else {
            break;
        };
        if bytes.len() + part.len() > MAX_BYTES {
            return Ok(None);
        }
        bytes.extend_from_slice(&part);
    }
    Ok(match serde_json::from_slice(&bytes) {
        Ok(Value::Object(fields)) => Some(fields),
        _ => None,
    })
}

/// The fields as a form (`application/x-www-form-urlencoded`).
pub(super) fn form<'a>(fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    // The parser of addresses has the same rules for the part after `?`.
    let Ok(mut url) = Url::parse("form:x") else {
        return String::new();
    };
    url.query_pairs_mut().extend_pairs(fields);
    url.query().unwrap_or_default().to_owned()
}

/// The texts of a list. `None`: the field is missing or has another type.
pub(super) fn texts(fields: &JsonMap, name: &str) -> Option<Vec<String>> {
    let list = fields.get(name)?.as_array()?;
    let texts = list.iter().filter_map(Value::as_str);
    Some(texts.map(str::to_owned).collect())
}

pub(super) fn text<'a>(fields: &'a JsonMap, name: &str) -> Option<&'a str> {
    fields.get(name).and_then(Value::as_str)
}

pub(super) fn is_true(fields: &JsonMap, name: &str) -> bool {
    fields.get(name).and_then(Value::as_bool) == Some(true)
}

/// True for an address where the answer of a browser may go: `https`, or this computer.
pub(super) fn is_redirect_safe(url: &Url) -> bool {
    let is_safe =
        url.scheme() == "https" || (url.scheme() == "http" && reach(url) == Reach::ThisComputer);
    is_safe && url.host_str().is_some() && url.fragment().is_none()
}

/// True when the answer of the browser goes to a program on the computer of the person.
pub(super) fn is_this_computer(url: &Url) -> bool {
    reach(url) == Reach::ThisComputer
}

fn reach(url: &Url) -> Reach {
    let host = url.host_str().unwrap_or_default();
    let number = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(number) = number.parse::<IpAddr>() {
        return reach_of(number.to_canonical());
    }
    let name = host.trim_end_matches('.');
    if name == "localhost" || name.ends_with(".localhost") {
        Reach::ThisComputer
    } else {
        Reach::Open
    }
}

fn reach_of(number: IpAddr) -> Reach {
    let is_private = match number {
        IpAddr::V4(number) => {
            // 100.64.0.0/10 belongs to the network of a provider or a cloud.
            let is_shared = matches!(number.octets(), [100, 64..=127, ..]);
            number.is_private()
                || number.is_link_local()
                || number.is_broadcast()
                || number.octets().starts_with(&[0])
                || is_shared
        }
        IpAddr::V6(number) => {
            number.is_unique_local() || number.is_unicast_link_local() || number.is_unspecified()
        }
    };
    match (number.is_loopback(), is_private) {
        (true, _) => Reach::ThisComputer,
        (_, true) => Reach::PrivateNetwork,
        _ => Reach::Open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_taken(server: &str, address: &str) -> bool {
        Web::new(server, None).unwrap().address(address).is_some()
    }

    #[test]
    fn a_server_in_the_internet_cannot_send_the_program_into_its_own_network() {
        for address in [
            "http://auth.example.com/",
            "https://127.0.0.1/",
            "https://2130706433/",
            "https://localhost./",
            "https://a.localhost/",
            "https://10.1.2.3/",
            "https://172.16.0.1/",
            "https://192.168.1.1/",
            "https://169.254.169.254/",
            "https://100.100.0.1/",
            "https://0.0.0.0/",
            "https://[::1]/",
            "https://[::]/",
            "https://[::ffff:10.0.0.1]/",
            "https://[fd00::1]/",
            "https://[fe80::1]/",
            "https://name@auth.example.com/",
            "https://:word@auth.example.com/",
            "https://auth.example.com/#part",
            "file:///etc/hosts",
            "javascript:alert(1)",
            "auth.example.com",
        ] {
            assert!(
                !is_taken("https://mcp.example.com/mcp", address),
                "{address}"
            );
        }
        for address in ["https://auth.example.com/a?b=c", "https://93.184.216.34/"] {
            assert!(
                is_taken("https://mcp.example.com/mcp", address),
                "{address}"
            );
        }
    }

    #[test]
    fn a_server_on_this_computer_can_name_another_one_there() {
        for address in [
            "http://127.0.0.1:9/",
            "http://localhost/",
            "https://10.0.0.1/",
        ] {
            assert!(is_taken("http://localhost:8080/mcp", address), "{address}");
        }
        assert!(!is_taken("http://localhost:8080/mcp", "http://10.0.0.1/"));
    }

    #[test]
    fn metadata_can_be_next_to_the_server() {
        let web = Web::new("http://mcp.internal:8080/mcp", None).unwrap();
        let is_taken = |address| web.address_of_metadata(address).is_some();
        assert!(is_taken("http://mcp.internal:8080/.well-known/a"));
        assert!(!is_taken("http://mcp.internal:8081/.well-known/a"));
    }

    #[test]
    fn a_form_has_no_open_signs() {
        assert_eq!(form([("a", "b c&d=é+")]), "a=b+c%26d%3D%C3%A9%2B");
    }
}
