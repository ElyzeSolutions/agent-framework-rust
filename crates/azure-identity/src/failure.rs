//! Why a way to sign in gave no token.

use std::error::Error as _;

/// Why one way to sign in gave no token. It never holds a token or an answer of a service.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{name}: {text}")]
pub(crate) struct Failure {
    pub(crate) name: &'static str,
    pub(crate) text: String,
    /// This way is not set up here, so a chain tries the next one. Without it, the way is set up and somebody must repair it.
    pub(crate) is_missing: bool,
}

/// The longest text of an error. A program such as `az` can write pages.
const LONGEST: usize = 2_000;

impl Failure {
    pub(crate) fn missing(name: &'static str, text: impl Into<String>) -> Self {
        Self {
            name,
            text: text.into(),
            is_missing: true,
        }
    }

    pub(crate) fn broken(name: &'static str, text: impl Into<String>) -> Self {
        Self {
            name,
            text: text.into(),
            is_missing: false,
        }
    }

    /// The error of the library. The error itself stays here, because it can hold the whole answer of the service.
    pub(crate) fn of(name: &'static str, error: &azure_core::Error, is_missing: bool) -> Self {
        let text = if is_about_json(error) {
            // The text of such an error can have a part of the answer, and the answer has the token.
            "the answer cannot be read".to_owned()
        } else {
            error.to_string().trim().chars().take(LONGEST).collect()
        };
        Self {
            name,
            text,
            is_missing,
        }
    }
}

fn is_about_json(error: &azure_core::Error) -> bool {
    let mut next = error.source();
    while let Some(error) = next {
        let kind = error
            .downcast_ref::<azure_core::Error>()
            .map(azure_core::Error::kind);
        if error.is::<serde_json::Error>()
            || matches!(kind, Some(azure_core::error::ErrorKind::DataConversion))
        {
            return true;
        }
        next = error.source();
    }
    matches!(error.kind(), azure_core::error::ErrorKind::DataConversion)
}
