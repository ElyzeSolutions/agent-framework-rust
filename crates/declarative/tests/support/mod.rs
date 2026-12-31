//! What the tests of this crate share.

/// Reads a part of a definition from JSON, without any allowed value.
macro_rules! read {
    ($type:ident, $($json:tt)+) => {
        agent_framework_declarative::$type::from_value(
            &serde_json::json!($($json)+).into(),
            &agent_framework_declarative::AllowedValues::none(),
        )
        .unwrap()
    };
}
pub(crate) use read;

/// A text of a definition.
#[expect(
    clippy::unnecessary_wraps,
    reason = "each text of a definition is optional"
)]
pub fn text(text: &str) -> Option<String> {
    Some(text.to_owned())
}
