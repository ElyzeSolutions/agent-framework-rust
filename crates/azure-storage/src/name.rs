//! The names of containers and blobs. They are the ones of the .NET version.

use std::fmt::Write as _;

use agent_framework_agent::SessionKey;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::encoded;
use sha2::{Digest as _, Sha256};

/// The part of a key that chooses the folder.
const AGENT: &str = "agent";
/// The longest name that the service takes, and the length of the name without a prefix.
const LONGEST_NAME: usize = 1024;
const OWN_NAME: usize = 137;

/// The name of the blob: `v2/<agent>/<session>.json`. All owners of the key are in it, and nobody can read them from it.
pub(crate) fn blob_name(key: &SessionKey) -> Result<String> {
    let agent = key.owners().get(AGENT).ok_or_else(|| {
        let text = format!(
            "A session in Azure Blob Storage needs the owner '{AGENT}' in its key. Without it, two agents could use one session."
        );
        invalid(text)
    })?;
    let mut session = String::new();
    add(&mut session, 's', key.session_id());
    for (name, value) in key.owners().iter().filter(|(name, _)| *name != AGENT) {
        add(&mut session, 'n', name);
        add(&mut session, 'v', value);
    }
    Ok(format!("v2/{}/{}.json", hash(agent), hash(&session)))
}

/// The length keeps the parts apart: no text of a caller can look like two of them. .NET counts the units of UTF-16.
fn add(all: &mut String, kind: char, text: &str) {
    let length = text.encode_utf16().count();
    // Writing to a text never fails.
    let _ = write!(all, "{kind}{length}:{text}|");
}

fn hash(text: &str) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(text) {
        let _ = write!(out, "{byte:02X}");
    }
    out
}

/// The prefix as a part of a path, with a slash at its end.
pub(crate) fn prefix(text: &str) -> Result<String> {
    let text = text.trim_matches('/');
    if text.is_empty() {
        return Ok(String::new());
    }
    let longest = LONGEST_NAME - OWN_NAME - 1;
    if text.encode_utf16().count() > longest {
        let text = format!("The prefix of the blob names must not exceed {longest} characters.");
        return Err(invalid(text));
    }
    let mut parts = text.split('/');
    // An address without such a part would be another place, also outside of the container.
    if parts.any(|part| matches!(part, "" | "." | "..")) {
        let text = "A part of the prefix of the blob names must not be empty, '.' or '..'.";
        return Err(invalid(text));
    }
    let parts: Vec<_> = text.split('/').map(encoded).collect();
    Ok(format!("{}/", parts.join("/")))
}

/// The rules of the service. So a name can never be another place.
pub(crate) fn check_container(name: &str) -> Result<()> {
    let is_known = |letter: u8| matches!(letter, b'a'..=b'z' | b'0'..=b'9' | b'-');
    let is_possible = (3..=63).contains(&name.len())
        && name.bytes().all(is_known)
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if is_possible {
        return Ok(());
    }
    Err(invalid(
        "The name of the container is not possible: 3 to 63 small letters, digits and single hyphens.",
    ))
}

pub(crate) fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
