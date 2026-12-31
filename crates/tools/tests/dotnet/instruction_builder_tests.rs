use agent_framework_tools::code_act::parts::{INSTRUCTIONS, describe};
use agent_framework_tools::code_act::{FileMount, MountMode};

use crate::sample::tool;

#[test]
fn build_context_instructions_contains_execute_code_name() {
    assert!(INSTRUCTIONS.contains("`execute_code`"));
}

#[test]
fn build_execute_code_description_mentions_tools_when_provided() {
    let tools = [
        tool("get_weather", "Returns current weather."),
        tool("ping", " "),
    ];
    let description = describe(&tools, &[]);
    let expected = "via `await call_tool(\"<name>\", **kwargs)`:\n- `get_weather`: Returns current weather.\n- `ping`";
    assert!(description.ends_with(expected), "{description}");
}

#[test]
fn build_execute_code_description_mentions_mounts_when_provided() {
    let mounts = [
        FileMount::new("/host/data", "/app/data").unwrap(),
        FileMount::new("/host/more", "/app/more")
            .unwrap()
            .with_mode(MountMode::ReadOnly),
    ];
    let description = describe(&[], &mounts);
    let expected =
        "\n- `/app/data` -> `/host/data` (ReadWrite)\n- `/app/more` -> `/host/more` (ReadOnly)";
    assert!(description.ends_with(expected), "{description}");
}
