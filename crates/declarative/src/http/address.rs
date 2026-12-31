//! Checks and composes an address.

use agent_framework_core::types::{Error, ErrorKind, Result};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::Url;

/// All characters of a name or a value that would mean something in a query.
const PART: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// Reads an absolute address of HTTP or HTTPS. The result is in its normal form, so a check and the request see the same path.
pub(super) fn parse(address: &str) -> Result<Url> {
    let absolute = || invalid("The URL of a request must be an absolute HTTP or HTTPS URL");
    // The parser repairs these, but a repaired address is not what a person read and allowed.
    if address.chars().any(|one| one.is_control() || one == '\\') || address.trim() != address {
        return Err(invalid(
            "The URL of a request has a character that is not allowed",
        ));
    }
    let (scheme, rest) = address.split_once("://").ok_or_else(absolute)?;
    let is_http = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    if !is_http || rest.starts_with(['/', '?', '#']) || rest.is_empty() {
        return Err(absolute());
    }
    // The error of the parser does not show the address.
    Url::parse(address).map_err(|error| {
        let text = format!("The URL of a request is not valid: {error}");
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })
}

/// Adds parameters after the query of the address. What is there stays as it is, because it can be signed.
pub(super) fn with_query(mut url: Url, more: &[(String, String)]) -> Url {
    let encoded = |text| utf8_percent_encode(text, PART);
    let named = more.iter().filter(|(name, _)| !name.is_empty());
    let added = named.map(|(name, value)| format!("{}={}", encoded(name), encoded(value)));
    let own = url.query().filter(|query| !query.is_empty());
    let all: Vec<String> = own.map(str::to_owned).into_iter().chain(added).collect();
    let query = all.join("&");
    url.set_query(Some(query.as_str()).filter(|query| !query.is_empty()));
    url
}

/// The address for an error or a log: without a password and without the values of the query.
pub(crate) fn without_secrets(address: &str) -> String {
    let end = address.find(['?', '#']).unwrap_or(address.len());
    let (path, query) = address.split_at(end);
    let path = match path.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split('/').next().unwrap_or_default();
            let name = host.rsplit('@').next().unwrap_or_default();
            let path = rest.get(host.len()..).unwrap_or_default();
            format!("{scheme}://{name}{path}")
        }
        None => path.to_owned(),
    };
    let mark = if query.is_empty() { "" } else { "?***" };
    let line: String = path
        .chars()
        .map(|one| if one.is_control() { ' ' } else { one })
        .collect();
    line + mark
}

#[cfg(test)]
mod tests {
    use super::{parse, with_query, without_secrets};

    #[test]
    fn an_address_for_a_log_has_no_secret() {
        let cases = [
            ("https://api.test/items", "https://api.test/items"),
            (
                "https://api.test/items?sig=abc#x",
                "https://api.test/items?***",
            ),
            ("https://me:secret@api.test/a@b", "https://api.test/a@b"),
            ("https://me:sec@ret@api.test", "https://api.test"),
            ("no address\r\nat all", "no address  at all"),
        ];
        for (address, shown) in cases {
            assert_eq!(without_secrets(address), shown);
        }
    }

    #[test]
    fn an_address_that_a_parser_would_repair_is_refused() {
        for address in [
            "https:/api.test",
            "https:api.test",
            "https:///api.test",
            "https://",
            "https://api.test\\@other.test",
            " https://api.test",
            "https://api.te\tst",
            "file:///etc/passwd",
            "",
        ] {
            assert!(parse(address).is_err(), "{address}");
        }
    }

    #[test]
    fn a_query_stays_and_grows() {
        let url = parse("https://api.test/s?a=%20b&c").unwrap();
        let more = [
            ("k&".to_owned(), "a/b c".to_owned()),
            (String::new(), "x".to_owned()),
        ];
        let url = with_query(url, &more);
        assert_eq!(url.as_str(), "https://api.test/s?a=%20b&c&k%26=a%2Fb%20c");
    }
}
