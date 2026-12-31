//! What the MCP server says about its sign-in (RFC 9728).

use agent_framework_core::types::JsonMap;
use reqwest::Url;

use super::problem::{SignInProblem, Stop};
use super::web::{Web, text, texts};

/// The MCP server as its authorization server knows it.
pub(super) struct Resource {
    /// The name for the field `resource` (RFC 8707). A token is only for this server then.
    pub(super) name: String,
    /// The authorization server.
    pub(super) issuer: String,
    /// The rights that the server knows.
    pub(super) scopes: Vec<String>,
}

/// Reads the metadata at the address of the refusal, or at the places that the standard names.
///
/// A server without metadata is its own authorization server, as in the protocol of 2025-03-26.
pub(super) async fn find(
    web: &Web,
    given: Option<&str>,
    is_trusted: impl Fn(&str) -> bool,
) -> Result<Resource, Stop> {
    let given = given.and_then(|address| web.address_of_metadata(address));
    let mut failure = None;
    for place in given.into_iter().chain(places(&web.server)) {
        let metadata = match web.metadata(place).await {
            Ok(metadata) => metadata,
            // It does not say that there is no metadata, but another place can have it.
            Err(stop) => {
                failure = Some(stop);
                continue;
            }
        };
        let Some((name, issuers, metadata)) = metadata.and_then(read) else {
            continue;
        };
        if !covers(&name, &web.server) {
            return Err(SignInProblem::WrongResource.into());
        }
        let issuer = issuers.into_iter().find(|issuer| is_trusted(issuer));
        return Ok(Resource {
            name,
            issuer: issuer.ok_or(SignInProblem::UntrustedIssuer)?,
            scopes: texts(&metadata, "scopes_supported").unwrap_or_default(),
        });
    }
    if let Some(failure) = failure {
        return Err(failure);
    }
    let issuer = web.server.origin().ascii_serialization();
    if !is_trusted(&issuer) {
        return Err(SignInProblem::UntrustedIssuer.into());
    }
    Ok(Resource {
        name: name_of(&web.server),
        issuer,
        scopes: Vec::new(),
    })
}

/// `None`: these are no metadata of a resource.
fn read(metadata: JsonMap) -> Option<(String, Vec<String>, JsonMap)> {
    let name = text(&metadata, "resource")?.to_owned();
    let issuers = texts(&metadata, "authorization_servers")?;
    (!issuers.is_empty()).then_some((name, issuers, metadata))
}

/// First the place for this path of the server, and then the one for the whole server.
fn places(server: &Url) -> Vec<Url> {
    let path = server.path().trim_end_matches('/');
    let mut paths = vec![path];
    if !path.is_empty() {
        paths.push("");
    }
    let places = paths.into_iter().map(|path| {
        let mut place = server.clone();
        place.set_query(None);
        place.set_path(&format!("/.well-known/oauth-protected-resource{path}"));
        place
    });
    places.collect()
}

/// True when the metadata is for this server or for a part of its address.
fn covers(name: &str, server: &Url) -> bool {
    let Ok(name) = Url::parse(name) else {
        return false;
    };
    let rest = server
        .path()
        .strip_prefix(name.path().trim_end_matches('/'));
    name.origin() == server.origin()
        && name.fragment().is_none()
        && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The address of the server, without a `/` at its end when it has no path.
pub(super) fn name_of(server: &Url) -> String {
    let name = server.as_str();
    match (server.path(), server.query()) {
        ("/", None) => name.trim_end_matches('/').to_owned(),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_only_for_its_own_server() {
        let server = Url::parse("https://mcp.example.com/a/b").unwrap();
        for name in [
            "https://mcp.example.com/a/b",
            "https://MCP.example.com:443/a/",
            "https://mcp.example.com",
        ] {
            assert!(covers(name, &server), "{name}");
        }
        for name in [
            "https://mcp.example.com/a/b/c",
            "https://mcp.example.com/a/bc",
            "https://mcp.example.com/a/b#c",
            "https://example.com/",
            "http://mcp.example.com/",
            "https://mcp.example.com:8443/",
            "mcp",
        ] {
            assert!(!covers(name, &server), "{name}");
        }
    }

    #[test]
    fn the_places_have_an_order() {
        let places = |server| {
            let places = places(&Url::parse(server).unwrap()).into_iter();
            places.map(String::from).collect::<Vec<_>>()
        };
        let root = "https://a.example/.well-known/oauth-protected-resource";
        let path = format!("{root}/b/mcp");
        assert_eq!(
            places("https://a.example/b/mcp/?c=d"),
            [path.as_str(), root]
        );
        assert_eq!(places("https://a.example/"), [root]);
    }
}
