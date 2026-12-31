//! What a card says about the types of the parts.

use a2a::{Part, PartContent};
use agent_framework_core::types::{DataUri, Result};

use super::invalid;

pub(super) const TEXT: &str = "text";
pub(super) const BYTES: &str = "application/octet-stream";
pub(super) const JSON: &str = "application/json";

/// The types of parts that a card names, for example `text`, `application/json` or `image/*`.
///
/// ```
/// use agent_framework_a2a::Modes;
///
/// let modes = Modes::new(["text", "image/*"])?;
/// assert!(modes.allows("image/png"));
/// assert!(!modes.allows("audio/wav"));
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modes(Vec<String>);

impl Modes {
    /// Takes the names of a card.
    ///
    /// # Errors
    ///
    /// A name is empty.
    pub fn new<M: Into<String>>(names: impl IntoIterator<Item = M>) -> Result<Self> {
        let names: Vec<String> = names.into_iter().map(Into::into).collect();
        if names.iter().any(|name| name.trim().is_empty()) {
            return Err(invalid("A2A modes must be non-empty strings."));
        }
        Ok(Self(names))
    }

    /// The names, as the program wrote them.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.0
    }

    /// True when a part of this type is good. Upper and lower case are the same, and `image/*` names all types of images.
    #[must_use]
    pub fn allows(&self, mode: &str) -> bool {
        let mode = mode.to_lowercase();
        self.0.iter().any(|name| {
            let name = name.trim().to_lowercase();
            let group = name.strip_suffix('*').filter(|group| group.ends_with('/'));
            name == mode || group.is_some_and(|group| mode.starts_with(group))
        })
    }

    /// The names in order, for a message.
    pub(super) fn listed(&self) -> String {
        let mut names: Vec<_> = self.0.iter().map(|name| format!("'{name}'")).collect();
        names.sort_unstable();
        format!("[{}]", names.join(", "))
    }

    pub(super) fn check_input(&self, parts: &[Part]) -> Result<()> {
        // A caller could send any file with an address that says nothing.
        self.check(parts, "input", |url| Some(type_in(url)))
    }

    pub(super) fn check_output(&self, parts: &[Part]) -> Result<()> {
        self.check(parts, "output", |_| None)
    }

    fn check(
        &self,
        parts: &[Part],
        direction: &str,
        of_url: impl Fn(&str) -> Option<String>,
    ) -> Result<()> {
        for part in parts {
            let named = part.media_type.clone().filter(|name| !name.is_empty());
            let mode = match &part.content {
                PartContent::Text(_) => Some(TEXT.to_owned()),
                PartContent::Data(_) => Some(JSON.to_owned()),
                PartContent::Raw(_) => named.or_else(|| Some(BYTES.to_owned())),
                PartContent::Url(url) => named.or_else(|| of_url(url)),
            };
            let Some(mode) = mode.filter(|mode| !self.allows(mode)) else {
                continue;
            };
            return Err(invalid(format!(
                "A2A {direction} part mode '{mode}' is not included in the advertised modes: {}.",
                self.listed()
            )));
        }
        Ok(())
    }
}

/// The type that an address names itself. Only a `data:` address can.
fn type_in(url: &str) -> String {
    let start = url.get(..5).unwrap_or_default();
    let data = start
        .eq_ignore_ascii_case("data:")
        .then(|| DataUri::parse(url));
    match data {
        Some(Ok(data)) => data.media_type.to_owned(),
        _ => BYTES.to_owned(),
    }
}
