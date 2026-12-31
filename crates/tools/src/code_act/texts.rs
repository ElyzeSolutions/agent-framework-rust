//! What the model reads about local code.

use std::fmt::Write as _;

use agent_framework_core::Tool;

use super::FileMount;

/// The instructions about the tool.
pub const INSTRUCTIONS: &str = "You can execute Python code locally by calling the `execute_code` tool. \
    Any tools listed in the tool's description are only accessible from within the executed \
    code via `await call_tool(\"<name>\", **kwargs)` \u{2014} they cannot be invoked directly. \
    State does not persist between calls; pass any required values in the code you execute.";

/// The description of the tool, with the tools that the code can call and the folders that it can use.
#[must_use]
pub fn describe(tools: &[Tool], mounts: &[FileMount]) -> String {
    // .NET promises the value of a variable `result`, but its runner gives the one of the last line.
    let mut text = "Executes Python code locally in the agent environment. \
        Pass the full source to execute via the `code` parameter. \
        Returns the captured stdout/stderr and the value of the last line when it is an expression."
        .to_owned();
    if !tools.is_empty() {
        text.push_str(
            "\n\nThe following host tools are available inside the executed code via `await call_tool(\"<name>\", **kwargs)`:",
        );
        for tool in tools {
            let _ = write!(text, "\n- `{}`", tool.name());
            let description = &tool.spec().description;
            if !description.trim().is_empty() {
                let _ = write!(text, ": {description}");
            }
        }
    }
    if !mounts.is_empty() {
        text.push_str(
            "\n\nFilesystem access (host paths are exposed directly; mount paths shown are for description):",
        );
        for mount in mounts {
            let _ = write!(
                text,
                "\n- `{}` -> `{}` ({:?})",
                mount.mount_path(),
                mount.host_path().display(),
                mount.mode()
            );
        }
    }
    text
}
