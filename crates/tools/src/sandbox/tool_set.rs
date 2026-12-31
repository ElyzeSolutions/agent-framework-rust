//! The tools that the code in a sandbox can call.

use agent_framework_core::{Tool, ToolRunner};

use crate::code_act::EXECUTE_CODE;

/// The properties of a tool that the security middleware reads.
const SECURITY_KEYS: [&str; 9] = [
    "source_integrity",
    "confidentiality",
    "max_allowed_confidentiality",
    "accepts_untrusted",
    "standing_guidance",
    "agent_framework.security.principals",
    "_agent_framework_internal_security_tool",
    "_mcp_server_ifc_policy",
    "_mcp_trust_server_ifc",
];

/// Tools with different names, in the order of their registration.
///
/// The tool `execute_code` itself is left out: code must not start itself again. A tool of the model service is left out too, because only
/// the service can run it.
#[derive(Debug, Clone, Default)]
pub struct ToolSet(Vec<Tool>);

impl ToolSet {
    /// Adds tools. A tool replaces the one with the same name, and goes to the end.
    ///
    /// A tool with a security property gets one warning in the log: middleware does not see the calls inside of the code.
    pub fn add(&mut self, tools: impl IntoIterator<Item = Tool>) {
        for tool in tools {
            if tool.name() == EXECUTE_CODE || matches!(tool.runner(), ToolRunner::Service(_)) {
                continue;
            }
            let known = self.0.iter().position(|known| known.name() == tool.name());
            let known = known.map(|place| self.0.remove(place));
            if !known.is_some_and(|known| known.is_same(&tool)) {
                warn_about_security(&tool);
            }
            self.0.push(tool);
        }
    }

    /// The tools.
    #[must_use]
    pub fn as_slice(&self) -> &[Tool] {
        &self.0
    }

    /// Removes a tool. The answer says whether it was there.
    pub fn remove(&mut self, name: &str) -> bool {
        let count = self.0.len();
        self.0.retain(|tool| tool.name() != name);
        self.0.len() < count
    }

    /// Removes all tools.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

fn warn_about_security(tool: &Tool) {
    let properties = &tool.spec().additional_properties;
    if SECURITY_KEYS
        .iter()
        .any(|key| properties.contains_key(*key))
    {
        tracing::warn!(
            tool = tool.name(),
            "FIDES is not supported with CodeAct providers. Metadata on tool '{}' will not be enforced through function middleware for \
             calls made inside generated code. Keep FIDES-dependent tools as direct agent tools, or label the outer execute_code result \
             with CodeAct additional_properties for coarse-grained handling.",
            tool.name()
        );
    }
}
