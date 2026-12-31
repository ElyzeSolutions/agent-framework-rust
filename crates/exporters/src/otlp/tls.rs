//! Own certificates for a connection with TLS.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};

/// The certificates for a connection with `https`. All of them are texts in the PEM format.
///
/// The debug text says only what is there.
#[derive(Clone, Default)]
pub struct Tls {
    /// The only certificates that the program trusts. Without them it trusts the ones of the system.
    pub(crate) trusted: Option<Vec<u8>>,
    /// The certificate of the program and its key, for a service that asks who calls.
    pub(crate) identity: Option<Identity>,
}

/// A certificate and its key.
#[derive(Clone)]
pub(crate) struct Identity {
    pub certificate: Vec<u8>,
    pub key: Vec<u8>,
}

impl Tls {
    /// The program trusts only the certificates that it named, and not the ones of the system.
    #[must_use]
    pub const fn has_own_trust(&self) -> bool {
        self.trusted.is_some()
    }

    /// The program shows a certificate of its own.
    #[must_use]
    pub const fn has_identity(&self) -> bool {
        self.identity.is_some()
    }
}

impl fmt::Debug for Tls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tls")
            .field("has_own_trust", &self.has_own_trust())
            .field("has_identity", &self.has_identity())
            .finish()
    }
}

/// A certificate or a key cannot be used. The text of the cause can have a part of it, so it is not here.
pub(super) fn wrong(what: &str) -> Error {
    let text = format!("The {what} for the telemetry is not a valid text in the PEM format.");
    Error::new(ErrorKind::InvalidValue, text)
}

/// Checks that a text has at least one block of the PEM format. Some libraries take a text without one and trust nobody.
pub(super) fn check(text: &[u8], what: &str) -> Result<()> {
    let start = b"-----BEGIN ";
    let has_block = text.windows(start.len()).any(|part| part == start);
    if has_block { Ok(()) } else { Err(wrong(what)) }
}
