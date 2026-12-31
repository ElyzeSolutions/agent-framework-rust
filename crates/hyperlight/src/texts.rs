//! What the model reads about the tool.

use std::fmt::Write as _;

use agent_framework_core::{DescriptionFormat, Tool};
use agent_framework_tools::sandbox::{ListStyle, tool_lines};

use super::{AllowedDomain, FileMount};

const STYLE: ListStyle = ListStyle {
    empty: "- No tools are currently registered inside the sandbox.",
    fence_indent: "",
};

/// What the model learns about the files. Paths of this computer are not in it.
#[must_use]
pub fn files(has_workspace: bool, mounts: &[FileMount]) -> String {
    if !has_workspace && mounts.is_empty() {
        return "Filesystem access is unavailable because no workspace root or file mounts are configured."
            .to_owned();
    }
    let mut text = "Filesystem access is enabled.\n\
        Read files from `/input`.\n\
        Write generated artifacts to `/output`; returned files will be attached to the tool result."
        .to_owned();
    if has_workspace {
        text.push_str("\nThe configured workspace root is available under `/input/`.");
    }
    if !mounts.is_empty() {
        text.push_str("\nAdditional mounted paths:");
    }
    for mount in mounts {
        let _ = write!(text, "\n- `{}`", mount.mount_path());
    }
    text
}

fn network(domains: &[AllowedDomain]) -> String {
    if domains.is_empty() {
        return "Outbound network access is unavailable because no allow-listed targets are configured."
            .to_owned();
    }
    let mut text =
        "Outbound network access is allowed only for these configured targets:".to_owned();
    for domain in domains {
        let methods = domain.methods().map(|methods| methods.join(", "));
        let methods = methods
            .as_deref()
            .unwrap_or("all methods allowed by the backend");
        let _ = write!(text, "\n- `{}`: {methods}.", domain.target());
    }
    text
}

/// The instructions about the tool. `are_tools_visible` says that the model can also call the tools itself.
#[must_use]
pub fn instructions(has_files: bool, are_tools_visible: bool) -> String {
    let usage = if are_tools_visible {
        "Some tools may also appear directly, but prefer `execute_code` whenever you need to combine Python \
         control flow with sandbox tool calls."
    } else {
        "Provider-owned sandbox tools are not exposed separately; use `execute_code` when you need them."
    };
    let files = if has_files {
        " For larger artifacts, write them to `/output/<filename>` instead — returned files will be \
         attached to the tool result."
    } else {
        ""
    };
    format!(
        "You have one primary tool: execute_code.

Prefer one execute_code call per request when possible.
Its tool description contains the current `call_tool(...)` guidance, sandbox
tool registry, and capability limits.

To surface results from `execute_code`, end the code with `print(...)`; the sandbox does not \
         return the value of the last expression.{files}

{usage}
"
    )
}

/// The description of the tool.
#[must_use]
pub fn describe(
    tools: &[Tool],
    has_workspace: bool,
    mounts: &[FileMount],
    domains: &[AllowedDomain],
    format: &DescriptionFormat,
) -> String {
    let files = files(has_workspace, mounts);
    let network = network(domains);
    let tools = tool_lines(tools, format, STYLE);
    format!(
        "Execute Python in an isolated Hyperlight sandbox.

Inside the sandbox, `call_tool(name, **kwargs)` is available as a built-in for
registered host callbacks. Use the tool name as the first argument and keyword
arguments only. Do not pass a dict or any other positional arguments after the
tool name.

Registered sandbox tools:
{tools}

Filesystem capabilities:
{files}

Network capabilities:
{network}

Prefer `execute_code` when you need to combine one or more `call_tool(...)`
calls with Python control flow, loops, or post-processing.
"
    )
}
