//! The provider.

use agent_framework_core::{DescriptionFormat, Instructions, ParameterFormat, Turn};
use agent_framework_monty::{FileMount, MontyOptions};
use serde_json::{Value, json};

use super::texts::{by_tool, description, formatted, schemas};
use crate::common::{idle, with_tools};
use crate::helpers::{add_tool, mul_tool, turn_of};

fn text_of(turn: &Turn) -> String {
    let texts = turn.instructions.iter().map(|part| match part {
        Instructions::Text(text) => text.as_str(),
        Instructions::Parts(_) => panic!("the instructions are one text"),
    });
    texts.collect()
}

#[tokio::test]
async fn test_provider_injects_execute_code_tool_and_instructions() {
    let provider = idle(with_tools(vec![add_tool()]));
    let turn = turn_of(&provider).await;
    let state: Value = turn.session.get("monty_codeact").unwrap().unwrap();
    assert_eq!(state["tool_names"], json!(["add_tool"]));
    assert!(text_of(&turn).contains("add_tool"));
    assert_eq!(turn.tools.len(), 1);
    assert_eq!(turn.tools[0].name(), "execute_code");
}

#[tokio::test]
async fn test_provider_parameter_documentation_and_run_state() {
    let json = ParameterFormat::Json;
    for (format, state) in [
        (
            DescriptionFormat::All(ParameterFormat::Compact),
            json!("compact"),
        ),
        (DescriptionFormat::All(json), json!("json")),
        (by_tool(&[("add_tool", json)]), json!({"add_tool": "json"})),
    ] {
        let provider = formatted(vec![add_tool(), mul_tool()], format);
        let turn = turn_of(&provider).await;
        let instructions = text_of(&turn);
        let description = &turn.tools[0].spec().description;
        // Both have the same list of tools.
        let list = |text: &str| {
            let (_, rest) = text.split_once("Registered tools:\n").unwrap();
            rest.split("\n\n").next().unwrap().to_owned()
        };
        assert_eq!(list(&instructions), list(description));
        assert!(list(description).contains("mul_tool"));
        assert!(instructions.contains("Provider-owned sandbox tools are not exposed separately"));
        let saved: Value = turn.session.get("monty_codeact").unwrap().unwrap();
        assert_eq!(saved["tool_description_format"], state);
    }
}

#[tokio::test]
async fn test_provider_copies_format_mapping_and_snapshots_dynamic_registry() {
    let json = ParameterFormat::Json;
    let format = by_tool(&[("add_tool", json), ("mul_tool", json)]);
    let provider = formatted(vec![add_tool()], format);
    let first = turn_of(&provider).await;
    let before = first.tools[0].spec().description.clone();
    assert_eq!(schemas(&before), [(*add_tool().spec().parameters).clone()]);
    provider.clear_tools();
    provider.add_tools([mul_tool()]);
    let second = turn_of(&provider).await;
    let after = &second.tools[0].spec().description;
    assert_eq!(schemas(after), [(*mul_tool().spec().parameters).clone()]);
    let state: Value = second.session.get("monty_codeact").unwrap().unwrap();
    let formats = json!({"add_tool": "json", "mul_tool": "json"});
    assert_eq!(state["tool_description_format"], formats);
    assert_eq!(first.tools[0].spec().description, before);
}

#[tokio::test]
async fn test_provider_delegates_tool_management_to_internal_tool() {
    let provider = idle(MontyOptions::default());
    provider.add_tools([add_tool(), mul_tool()]);
    provider.remove_tool("add_tool");
    let text = turn_of(&provider).await.tools[0].spec().description.clone();
    assert!(text.contains("mul_tool") && !text.contains("add_tool"));
    provider.clear_tools();
    assert!(description(&provider).contains("No tools are currently registered."));
}

#[tokio::test]
async fn test_provider_delegates_file_mount_management_to_internal_tool() {
    let folder = tempfile::tempdir().unwrap();
    let provider = idle(MontyOptions::default());
    let mount = |path: &str| FileMount::new(folder.path(), path).unwrap();
    provider.add_file_mounts([mount("/work")]);
    assert_eq!(provider.file_mounts()[0].mount_path(), "/work");
    let text = &turn_of(&provider).await.tools[0].spec().description.clone();
    assert!(text.contains("- `/work` (overlay)"));
    assert!(provider.remove_file_mount("work"));
    assert_eq!(provider.file_mounts(), []);
    provider.add_file_mounts([mount("/again")]);
    provider.clear_file_mounts();
    assert_eq!(provider.file_mounts(), []);
}
