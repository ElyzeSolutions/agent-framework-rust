//! Names of remote tools and prompts, and names in the settings of the program.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::{Error, ErrorKind, Result};

/// Characters that a prefix must not have at its end, and a name behind a prefix not at its start.
const JOINTS: [char; 3] = ['_', '.', '-'];

/// The name with only characters that each model service accepts.
#[must_use]
pub fn normalize_name(name: &str) -> String {
    let keep = |c: char| {
        if c.is_ascii_alphanumeric() || JOINTS.contains(&c) {
            c
        } else {
            '-'
        }
    };
    name.chars().map(keep).collect()
}

/// The name for the model: the normalized name behind the prefix.
#[must_use]
pub fn prefixed_name(normalized: &str, prefix: Option<&str>) -> String {
    let prefix = normalize_name(prefix.unwrap_or_default());
    let prefix = prefix.trim_end_matches(JOINTS);
    if prefix.is_empty() {
        return normalized.to_owned();
    }
    match normalized.trim_start_matches(JOINTS) {
        "" => prefix.to_owned(),
        name => format!("{prefix}_{name}"),
    }
}

/// The names of one remote tool or prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Names {
    /// As the server says it.
    pub(crate) remote: String,
    pub(crate) normalized: String,
    /// For the model.
    pub(crate) local: String,
}

impl Names {
    pub(crate) fn new(remote: &str, prefix: Option<&str>) -> Self {
        let normalized = normalize_name(remote);
        Self {
            local: prefixed_name(&normalized, prefix),
            remote: remote.to_owned(),
            normalized,
        }
    }

    /// Names in the settings that mean this tool. The local name counts only when the remote one needed no change: else a setting
    /// for `delete.file` could allow `delete/file`.
    fn in_settings(&self) -> impl Iterator<Item = &str> {
        let local = (self.normalized == self.remote && self.local != self.remote)
            .then_some(self.local.as_str());
        [Some(self.remote.as_str()), local].into_iter().flatten()
    }

    /// True when a list of the settings names this tool.
    pub(crate) fn is_in(&self, names: &BTreeSet<String>) -> bool {
        self.in_settings().any(|name| names.contains(name))
    }
}

/// Checks that no name of the settings means two remote tools.
pub(crate) fn check_settings<'a>(
    configured: &BTreeSet<&str>,
    tools: impl Iterator<Item = &'a Names>,
) -> Result<()> {
    let mut meanings: BTreeMap<&str, &str> = BTreeMap::new();
    for tool in tools {
        for name in tool.in_settings().filter(|name| configured.contains(name)) {
            let first = *meanings.entry(name).or_insert(&tool.remote);
            if first != tool.remote {
                let text = format!(
                    "MCP configuration name '{name}' is ambiguous: it matches raw remote names '{first}' and '{}'. \
                     Use an unambiguous name or a different tool_name_prefix.",
                    tool.remote
                );
                return Err(Error::new(ErrorKind::ToolExecution, text));
            }
        }
    }
    Ok(())
}
