//! Says which framework sends a request.

use http::header::USER_AGENT;
use http::{HeaderMap, HeaderValue};

const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
const VERSION: &str = concat!("rust/", env!("CARGO_PKG_VERSION"));

/// The variable that turns off [`name_product`], with the value `true` or `1`.
pub const PRODUCT_SWITCH: &str = "AGENT_FRAMEWORK_USER_AGENT_DISABLED";

/// Adds the name and the version of the framework to the headers of a client. `User-Agent` of the program stays behind it.
///
/// `switch` is the value of the variable [`PRODUCT_SWITCH`].
pub fn name_product(headers: &mut HeaderMap, switch: Option<&str>) {
    if switch.is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true")) {
        return;
    }
    let own = headers
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok());
    let all = own.map(|own| HeaderValue::from_str(&format!("{PRODUCT} {own}")));
    let value = all.and_then(Result::ok);
    headers.insert(
        USER_AGENT,
        value.unwrap_or_else(|| HeaderValue::from_static(PRODUCT)),
    );
    headers.insert("agent-framework-version", HeaderValue::from_static(VERSION));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_goes_before_the_one_of_the_program() {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static("shop/2"));
        name_product(&mut headers, Some("no"));
        assert_eq!(headers[USER_AGENT], format!("{PRODUCT} shop/2"));
        assert_eq!(headers["agent-framework-version"], VERSION);
    }

    #[test]
    fn the_switch_turns_it_off() {
        for switch in ["1", "true", "TRUE"] {
            let mut headers = HeaderMap::new();
            name_product(&mut headers, Some(switch));
            assert!(headers.is_empty());
        }
    }
}
