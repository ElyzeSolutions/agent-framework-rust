//! What Claude Code gets of the environment of this process.

use std::collections::BTreeMap;
use std::ffi::OsString;

use crate::ClaudeOptions;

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

/// Variables of Claude Code, with its sign-in.
const OWN: [&str; 2] = ["ANTHROPIC_", "CLAUDE_"];

pub(super) fn variables(options: &ClaudeOptions) -> BTreeMap<String, OsString> {
    let process = std::env::vars_os().filter_map(|(name, value)| {
        let name = name.into_string().ok()?;
        (options.inherit_environment || is_needed(&name)).then_some((name, value))
    });
    let mut all: BTreeMap<_, _> = process.collect();
    // With it, a Claude Code inside of another one does not start.
    all.remove("CLAUDECODE");
    // The label of the program around this one.
    all.insert("CLAUDE_CODE_ENTRYPOINT".into(), "sdk-rust".into());
    let own = options.env.iter();
    all.extend(own.map(|(name, value)| (name.clone(), value.into())));
    if options.enable_file_checkpointing {
        let name = "CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING";
        all.insert(name.into(), "true".into());
    }
    if let Some(folder) = &options.cwd {
        all.insert("PWD".into(), folder.into());
    }
    all
}

fn is_needed(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    USUAL.contains(&upper.as_str())
        || (OWN.iter().any(|start| upper.starts_with(start))
            // These are the settings of the agent in this process.
            && !upper.starts_with(crate::ClaudeSettings::PREFIX))
}
