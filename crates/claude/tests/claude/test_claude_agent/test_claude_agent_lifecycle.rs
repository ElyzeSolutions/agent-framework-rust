use agent_framework_core::Agent;
use agent_framework_testkit::tool;

use super::greet;
use crate::fake::FakeClaude;

#[test]
fn test_custom_tools_stored_from_constructor() {
    let agent = FakeClaude::default()
        .builder()
        .tools(vec![greet()])
        .build()
        .unwrap();
    assert_eq!(agent.tools()[0].name(), "greet");
}

#[test]
fn test_multiple_custom_tools() {
    let farewell = tool("farewell", &["name"], |_| "Goodbye!".to_owned());
    let agent = FakeClaude::default()
        .builder()
        .tools(vec![greet(), farewell]);
    assert_eq!(agent.build().unwrap().tools().len(), 2);
}

#[test]
fn test_builtin_tools_in_a_tuple_are_recognized() {
    let agent = FakeClaude::default()
        .builder()
        .built_in_tools(["Read", "Bash"])
        .build()
        .unwrap();
    assert_eq!(
        agent.options().built_in_tools.clone().unwrap(),
        ["Read", "Bash"]
    );
    assert_eq!(agent.tools().len(), 0);
}

#[test]
fn test_no_tools() {
    let agent = FakeClaude::default().agent();
    assert_eq!(agent.options().built_in_tools, None);
    assert_eq!(agent.tools().len(), 0);
}
