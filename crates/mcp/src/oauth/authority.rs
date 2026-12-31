//! What the authorization server says about itself (RFC 8414 and `OpenID` Connect Discovery).

use agent_framework_core::types::JsonMap;
use reqwest::Url;

use super::problem::{SignInProblem, Stop};
use super::web::{Web, is_true, text, texts};

/// An authorization server with checked addresses.
pub(super) struct Authority {
    /// Its name, letter by letter as in its metadata.
    pub(super) issuer: String,
    /// Where the person signs in.
    pub(super) authorization: Url,
    /// Where the program gets a token.
    pub(super) token: Url,
    /// Where a program registers.
    pub(super) registration: Option<Url>,
    /// It reads the description of a program at the address that is the id of the program.
    pub(super) reads_client_addresses: bool,
    /// Its answer in the browser has its name (RFC 9207).
    pub(super) names_itself: bool,
    /// It knows the right `offline_access`, which gives a refresh token.
    pub(super) knows_offline: bool,
    /// How a program can prove who it is. `None`: only with the header `Basic`.
    pub(super) proofs: Option<Vec<String>>,
}

pub(super) async fn find(web: &Web, issuer: &str) -> Result<Authority, Stop> {
    let address = web.address(issuer).or_else(|| {
        // An MCP server without metadata is its own authorization server. The addresses for the sign-in must be safe in each case.
        let is_server = issuer == web.server.origin().ascii_serialization();
        is_server.then(|| {
            let mut root = web.server.clone();
            root.set_path("/");
            root
        })
    });
    let address = address.ok_or(SignInProblem::UnsafeAddress)?;
    for place in places(&address) {
        if let Some(metadata) = web.metadata(place).await? {
            return read(web, issuer, &metadata).map_err(Stop::from);
        }
    }
    Err(SignInProblem::NoMetadata.into())
}

fn read(web: &Web, issuer: &str, metadata: &JsonMap) -> Result<Authority, SignInProblem> {
    let name = text(metadata, "issuer").ok_or(SignInProblem::WrongIssuer)?;
    if !is_same_issuer(name, issuer) {
        return Err(SignInProblem::WrongIssuer);
    }
    let proof = texts(metadata, "code_challenge_methods_supported");
    if !proof.is_some_and(|methods| methods.iter().any(|method| method == "S256")) {
        return Err(SignInProblem::NoPkce);
    }
    let address = |field| {
        let address = text(metadata, field).and_then(|address| web.address(address));
        address.ok_or(SignInProblem::UnsafeAddress)
    };
    let registration = match text(metadata, "registration_endpoint") {
        Some(_) => Some(address("registration_endpoint")?),
        None => None,
    };
    let scopes = texts(metadata, "scopes_supported").unwrap_or_default();
    Ok(Authority {
        issuer: name.to_owned(),
        authorization: address("authorization_endpoint")?,
        token: address("token_endpoint")?,
        registration,
        reads_client_addresses: is_true(metadata, "client_id_metadata_document_supported"),
        names_itself: is_true(metadata, "authorization_response_iss_parameter_supported"),
        knows_offline: scopes.iter().any(|scope| scope == "offline_access"),
        proofs: texts(metadata, "token_endpoint_auth_methods_supported"),
    })
}

fn places(issuer: &Url) -> Vec<Url> {
    const OAUTH: &str = "/.well-known/oauth-authorization-server";
    const OPENID: &str = "/.well-known/openid-configuration";
    let path = issuer.path().trim_end_matches('/');
    let paths = if path.is_empty() {
        vec![OAUTH.to_owned(), OPENID.to_owned()]
    } else {
        vec![
            format!("{OAUTH}{path}"),
            format!("{OPENID}{path}"),
            format!("{path}{OPENID}"),
        ]
    };
    let places = paths.into_iter().map(|path| {
        let mut place = issuer.clone();
        place.set_query(None);
        place.set_path(&path);
        place
    });
    places.collect()
}

/// Compares letter by letter. Only a `/` after the host does not count: many servers write it in one place and not in the other.
pub(super) fn is_same_issuer(one: &str, other: &str) -> bool {
    let is_with_slash = |short: &str, long: &str| {
        let is_host = short
            .split_once("://")
            .is_some_and(|(_, host)| !host.contains('/'));
        is_host && long.strip_suffix('/') == Some(short)
    };
    one == other || is_with_slash(one, other) || is_with_slash(other, one)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_have_an_order() {
        let places = |issuer| {
            let places = places(&Url::parse(issuer).unwrap()).into_iter();
            places.map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(
            places("https://a.example/one/"),
            [
                "https://a.example/.well-known/oauth-authorization-server/one",
                "https://a.example/.well-known/openid-configuration/one",
                "https://a.example/one/.well-known/openid-configuration",
            ]
        );
        assert_eq!(
            places("https://a.example"),
            [
                "https://a.example/.well-known/oauth-authorization-server",
                "https://a.example/.well-known/openid-configuration",
            ]
        );
    }

    #[test]
    fn a_name_counts_letter_by_letter() {
        assert!(is_same_issuer("https://a.example", "https://a.example/"));
        assert!(is_same_issuer("https://a.example/", "https://a.example"));
        for other in [
            "https://a.example/one/",
            "https://A.example/one",
            "https://a.example:443/one",
            "https://a.example",
        ] {
            assert!(!is_same_issuer("https://a.example/one", other), "{other}");
        }
    }
}
