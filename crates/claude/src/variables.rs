//! What Claude Code gets of the environment of this process.

use std::collections::BTreeMap;
use std::ffi::OsString;

use crate::ClaudeOptions;

/// Variables of Claude Code, with its sign-in.
const OWN: [&str; 2] = ["ANTHROPIC_", "CLAUDE_"];

pub(super) fn variables(options: &ClaudeOptions) -> BTreeMap<String, OsString> {
    let mut all =
        agent_framework_program::variables(|name| options.inherit_environment || is_needed(name));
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
    OWN.iter().any(|start| name.starts_with(start))
        // These are the settings of the agent in this process.
        && !name.starts_with(crate::ClaudeSettings::PREFIX)
}
