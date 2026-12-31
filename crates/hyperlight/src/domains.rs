//! Places in the network that the code can reach.

use super::HyperlightError;

/// A name in the network that the code can reach, and what it can do there. Without one, the code has no network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedDomain {
    target: String,
    methods: Option<Vec<String>>,
}

impl AllowedDomain {
    /// Allows all methods of HTTP for a host. Of an address, only the host and its port count: `https://api.example.com/v1` allows all of
    /// `api.example.com`, also without encryption.
    ///
    /// # Errors
    ///
    /// The text names no host.
    pub fn new(target: &str) -> Result<Self, HyperlightError> {
        Ok(Self {
            target: normalize(target)?,
            methods: None,
        })
    }

    /// Allows only these methods, for example `GET`.
    ///
    /// # Errors
    ///
    /// There is no method, or one of them is no word.
    pub fn with_methods<M: AsRef<str>>(
        mut self,
        methods: impl IntoIterator<Item = M>,
    ) -> Result<Self, HyperlightError> {
        let methods = methods
            .into_iter()
            .map(|method| method_name(method.as_ref()));
        let mut methods = methods.collect::<Result<Vec<_>, _>>()?;
        methods.sort_unstable();
        methods.dedup();
        if methods.is_empty() {
            let text = "Allowed domain methods must not be empty when provided.";
            return Err(HyperlightError::Options(text.to_owned()));
        }
        self.methods = Some(methods);
        Ok(self)
    }

    /// The host, and its port when it has one.
    #[must_use]
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The methods. `None` allows all that the sandbox knows.
    #[must_use]
    pub fn methods(&self) -> Option<&[String]> {
        self.methods.as_deref()
    }

    /// The same rule for an address with this scheme.
    pub(crate) fn with_scheme(&self, scheme: &str) -> Self {
        Self {
            target: format!("{scheme}://{}", self.target),
            methods: self.methods.clone(),
        }
    }
}

/// The host of an address.
pub(crate) fn normalize(target: &str) -> Result<String, HyperlightError> {
    let text = target.trim();
    if text.is_empty() {
        let text = "Allowed domain entries must not be empty.";
        return Err(HyperlightError::Options(text.to_owned()));
    }
    let place = text.split_once("://").map_or(text, |(_, place)| place);
    let host = place.split(['/', '?', '#']).next().unwrap_or_default();
    // The model reads the name, so it is a name and nothing more. It also has no password.
    let is_fine = |letter: char| letter.is_alphanumeric() || "-_.:[]*".contains(letter);
    if host.is_empty() || !host.chars().all(is_fine) {
        let text = "Could not normalize an allowed domain entry: it names no host.";
        return Err(HyperlightError::Options(text.to_owned()));
    }
    Ok(host.to_lowercase())
}

fn method_name(method: &str) -> Result<String, HyperlightError> {
    let method = method.trim();
    if method.is_empty() || !method.chars().all(|letter| letter.is_ascii_alphabetic()) {
        let text = "HTTP method entries must not be empty, and they have only letters.";
        return Err(HyperlightError::Options(text.to_owned()));
    }
    Ok(method.to_ascii_uppercase())
}
