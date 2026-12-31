//! Names for the state store that show nothing about a person or a conversation.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};

/// The SHA-256 of these bytes in 64 hexadecimal letters.
pub(crate) fn sha256(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        // A `String` takes each text.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// The first letters of the hash.
pub(crate) fn short_sha256(bytes: &[u8]) -> String {
    let mut text = sha256(bytes);
    text.truncate(24);
    text
}

/// A name as a part of a path or of a file name.
pub(crate) fn segment(name: &str) -> String {
    URL_SAFE_NO_PAD.encode(name)
}
