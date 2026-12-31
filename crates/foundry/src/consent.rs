//! Requests for a consent: a tool of the service needs a person to sign in first.

use agent_framework_core::types::{ConsentRequest, Content, JsonMap, Raw};
use http::uri::Authority;
use serde_json::Value;

/// The type of the output item.
pub(crate) const ITEM: &str = "oauth_consent_request";
/// The type of the event that says the same.
pub(crate) const EVENT: &str = "response.oauth_consent_requested";

/// The content for an item or an event. `None` when its link is not safe to show.
///
/// The link can hold a code that works one time, so a log gets only the id.
pub(crate) fn content(source: &Value) -> Option<Content> {
    let text = |key: &str| {
        source
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    let id = text("id");
    let shown_id = id.unwrap_or("<unknown>");
    let link = text("consent_link").filter(|link| {
        let is_safe = is_safe(link);
        if !is_safe {
            tracing::warn!(
                "a consent request with a non-HTTPS consent_link is left out (item id={shown_id})"
            );
        }
        is_safe
    });
    let Some(link) = link else {
        tracing::warn!("a consent request came without valid consent_link (item id={shown_id})");
        return None;
    };
    let mut content = Content::from(ConsentRequest {
        id: id.map(str::to_owned),
        consent_link: link.to_owned(),
    });
    if let Some(label) = text("server_label") {
        let label = JsonMap::from_iter([("server_label".to_owned(), label.into())]);
        let mut both = label.clone();
        both.insert("openai".to_owned(), label.into());
        content.additional_properties = both;
    }
    content.raw = Raw::new(source.clone());
    Some(content)
}

/// True for an `https` address with a host that a person can see. A name before the host, a space or a backslash can hide the real host.
pub(crate) fn is_safe(link: &str) -> bool {
    let is_odd = |letter: char| letter.is_whitespace() || letter.is_control() || letter == '\\';
    let Some((scheme, rest)) = link.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https")
        && !link.contains(is_odd)
        && !host.contains('@')
        && host
            .parse::<Authority>()
            .is_ok_and(|host| !host.host().is_empty())
}
