//! Says which framework sends a request.

use http::{HeaderMap, HeaderValue};

use crate::add_product;

const VERSION: &str = concat!("rust/", env!("CARGO_PKG_VERSION"));

/// The variable that turns off [`name_product`], with the value `true` or `1`.
pub const PRODUCT_SWITCH: &str = "AGENT_FRAMEWORK_USER_AGENT_DISABLED";

/// Does the same as [`add_product`] when the person who runs the program does not forbid it.
///
/// `switch` is the value of the variable [`PRODUCT_SWITCH`].
pub fn name_product(headers: &mut HeaderMap, switch: Option<&str>) {
    if switch.is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true")) {
        return;
    }
    add_product(headers);
    headers.insert("agent-framework-version", HeaderValue::from_static(VERSION));
}

#[cfg(test)]
mod tests {
    use http::header::USER_AGENT;

    use super::*;
    use crate::PRODUCT;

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
