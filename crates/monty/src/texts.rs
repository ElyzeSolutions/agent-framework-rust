//! What the model reads about the tool.

use std::fmt::Write as _;

use agent_framework_core::{DescriptionFormat, Tool};
use agent_framework_tools::sandbox::{ListStyle, tool_lines};

use super::FileMount;

const STYLE: ListStyle = ListStyle {
    empty: "- No tools are currently registered.",
    fence_indent: "  ",
};

fn files(mounts: &[FileMount]) -> String {
    if mounts.is_empty() {
        return "Filesystem access is unavailable. OS-level paths raise `PermissionError`. \
            If you need files, ask the agent operator to configure `workspace_root` or `file_mounts`."
            .to_owned();
    }
    let mut text = "Filesystem access is enabled. Read and write paths via `pathlib.Path(...)` (or `os.path`).\n\
        Configured mounts:"
        .to_owned();
    for mount in mounts {
        let _ = write!(
            text,
            "\n- `{}` ({}",
            mount.mount_path(),
            mount.mode().as_str()
        );
        if let Some(limit) = mount.write_limit() {
            let _ = write!(text, ", write cap {limit} bytes");
        }
        text.push(')');
    }
    let writable = mounts.iter().filter(|mount| mount.is_writable());
    let writable: Vec<_> = writable
        .map(|mount| format!("`{}`", mount.mount_path()))
        .collect();
    if !writable.is_empty() {
        let _ = write!(
            text,
            "\nFiles written to {} are returned to the caller as attached files; \
             use these paths for any output artifacts. Capture file-count and byte limits apply across \
             all mounts per execution; omitted files are reported in one summary.",
            writable.join(", ")
        );
    }
    text
}

/// The instructions about the tool. `are_tools_visible` says that the model can also call the tools itself.
#[must_use]
pub fn instructions(
    tools: &[Tool],
    mounts: &[FileMount],
    format: &DescriptionFormat,
    are_tools_visible: bool,
) -> String {
    let files = files(mounts);
    let tools = tool_lines(tools, format, STYLE);
    let usage = if are_tools_visible {
        "Some tools may also appear directly, but prefer `execute_code` whenever you need to combine \
         Python control flow with sandbox tool calls."
    } else {
        "Provider-owned sandbox tools are not exposed separately; use `execute_code` when you need them."
    };
    format!(
        "You have one primary tool: `execute_code`.

Inside `execute_code`, call registered tools directly as async functions:
`result = await tool_name(param=value)`. Always use `await` and keyword arguments.
Your code is type-checked against the tool signatures below before execution.
`await call_tool('name', **kwargs)` is also supported as a fallback but is not type-checked.

For fan-out, use `asyncio.gather`:
`results = await asyncio.gather(tool_a(...), tool_b(...))`.

Surface results to the caller via `print(...)` (captured and returned as text)
or by ending the code with an expression whose value is JSON-encodable - the
value of the final expression is returned alongside captured stdout.

Filesystem capabilities:
{files}

Registered tools:
{tools}

Prefer a single `execute_code` call per request when possible, combining
multiple tool calls with Python control flow.

{usage}
"
    )
}

/// The description of the tool.
#[must_use]
pub fn describe(tools: &[Tool], mounts: &[FileMount], format: &DescriptionFormat) -> String {
    let files = files(mounts);
    let tools = tool_lines(tools, format, STYLE);
    format!(
        "Execute Python code in a Monty interpreter.

Inside the sandbox, call registered tools directly as typed async functions:
`result = await tool_name(param=value)`. Always use `await` and keyword arguments.
Code is type-checked against tool signatures before execution.
`await call_tool('name', **kwargs)` is also supported as a fallback.

For fan-out, use `asyncio.gather`:
`results = await asyncio.gather(tool_a(...), tool_b(...))`.

Filesystem capabilities:
{files}

Registered tools:
{tools}

Surface results via `print(...)` (captured and returned as text) or by ending
with an expression whose value is JSON-encodable.
"
    )
}
