//! What a program gets of the environment of this process.

use std::collections::BTreeMap;
use std::ffi::OsString;

/// What most programs need, and how to reach the internet.
const USUAL: [&str; 23] = [
    "ALL_PROXY",
    "APPDATA",
    "COMSPEC",
    "HOME",
    "HOMEDRIVE",
    "HOMEPATH",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "LANG",
    "LOCALAPPDATA",
    "LOGNAME",
    "NODE_EXTRA_CA_CERTS",
    "NO_PROXY",
    "PATH",
    "PATHEXT",
    "SHELL",
    "SYSTEMROOT",
    "TEMP",
    "TERM",
    "TMP",
    "TMPDIR",
    "USER",
    "USERPROFILE",
];

/// The variables of this process that most programs need, and the ones that this program needs too. `is_needed` gets each other name
/// in capital letters.
#[must_use]
pub fn variables(is_needed: impl Fn(&str) -> bool) -> BTreeMap<String, OsString> {
    let all = std::env::vars_os().filter_map(|(name, value)| {
        let name = name.into_string().ok()?;
        let upper = name.to_ascii_uppercase();
        (USUAL.contains(&upper.as_str()) || is_needed(&upper)).then_some((name, value))
    });
    all.collect()
}
