//! The oldest program that this agent can use.

use agent_framework_core::types::{Error, ErrorKind, Result};
use copilot_sdk::Client;

/// The SDK speaks with programs from this version on.
const MINIMUM: [u64; 3] = [1, 0, 113];

/// Asks the program for its version.
///
/// # Errors
///
/// It is too old, or nobody knows how old it is.
pub(super) async fn check(client: &Client) -> Result<()> {
    let status = client.get_status().await.map_err(|error| {
        let text = format!("{} but the version could not be determined.", required());
        Error::new(ErrorKind::Agent, text).with_source(error)
    })?;
    if read(&status.version).is_some_and(|version| version >= MINIMUM) {
        return Ok(());
    }
    let text = format!(
        "{} but version '{}' was detected.",
        required(),
        status.version
    );
    Err(Error::new(ErrorKind::Agent, text))
}

fn required() -> String {
    let [major, minor, patch] = MINIMUM;
    format!("GitHub Copilot CLI version {major}.{minor}.{patch} or higher is required,")
}

/// The three numbers at the start. What comes after them, for example `-3`, does not count.
fn read(version: &str) -> Option<[u64; 3]> {
    let version = version.trim_start();
    let mut parts = version.strip_prefix('v').unwrap_or(version).splitn(3, '.');
    let (major, minor) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let rest = parts.next()?;
    let end = rest.find(|letter: char| !letter.is_ascii_digit());
    let patch = rest.get(..end.unwrap_or(rest.len()))?.parse().ok()?;
    Some([major, minor, patch])
}
