//! What the model reads about the tools.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{DescriptionFormat, ParameterFormat, Tool};
use agent_framework_monty::parts::{describe, instructions};
use agent_framework_monty::{FileMount, MontyCodeActProvider, MontyOptions, MountMode};
use serde_json::{Value, json};

use crate::common::{idle, no_arguments, with_tools};
use crate::helpers::{add_tool, mul_tool};

const COMPACT: DescriptionFormat = DescriptionFormat::All(ParameterFormat::Compact);
const JSON: DescriptionFormat = DescriptionFormat::All(ParameterFormat::Json);

pub fn by_tool(formats: &[(&str, ParameterFormat)]) -> DescriptionFormat {
    let formats = formats.iter();
    let formats = formats.map(|(name, format)| ((*name).to_owned(), *format));
    DescriptionFormat::ByTool(formats.collect::<BTreeMap<_, _>>())
}

pub fn formatted(tools: Vec<Tool>, format: DescriptionFormat) -> MontyCodeActProvider {
    idle(MontyOptions {
        description_format: format,
        ..with_tools(tools)
    })
}

pub fn description(provider: &MontyCodeActProvider) -> String {
    provider.tool().spec().description.clone()
}

/// The schemas in the text.
pub fn schemas(text: &str) -> Vec<Value> {
    let blocks = text.split("```json\n").skip(1);
    let blocks = blocks.map(|block| block.split("```").next().unwrap());
    blocks
        .map(|block| serde_json::from_str(block).unwrap())
        .collect()
}

fn parameters(tool: &Tool) -> Value {
    (*tool.spec().parameters).clone()
}

fn schema_tool(name: &str, description: &str, schema: Value) -> Tool {
    Tool::with_schema(name, description, schema, |_: JsonMap, _| async { "" })
}

fn documented_tool() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Search text."},
            "count": {"type": "integer", "description": "Result count.", "default": 0},
            "enabled": {"type": "boolean", "default": false},
            "ratio": {"type": "number", "enum": [0.5, 1.0], "default": 0.5},
            "empty": {"type": "null", "default": null},
        },
        "required": ["query"],
    });
    schema_tool("documented", "Documented scalar parameters.", schema)
}

#[test]
fn test_dynamic_description_reflects_registered_tools() {
    let provider = idle(with_tools(vec![add_tool()]));
    let text = description(&provider);
    assert!(text.contains("add_tool") && text.contains("Monty"));
    provider.add_tools([mul_tool()]);
    assert!(description(&provider).contains("mul_tool"));
}

#[test]
fn test_compact_parameter_documentation() {
    let compact = ParameterFormat::Compact;
    for format in [COMPACT, by_tool(&[]), by_tool(&[("documented", compact)])] {
        let provider = formatted(vec![documented_tool()], format);
        for visible in [false, true] {
            let instructions = provider.instructions(visible);
            for text in [&description(&provider), &instructions] {
                for line in [
                    "- `documented`: Documented scalar parameters.",
                    "- `query` (string, required): Search text.",
                    "- `count` (integer, optional): Result count. Default: 0.",
                    "- `enabled` (boolean, optional) Default: false.",
                    "- `ratio` (number, optional) Allowed values: [0.5, 1.0]. Default: 0.5.",
                    "- `empty` (null, optional) Default: null.",
                    "await tool_name(param=value)",
                    "await call_tool('name', **kwargs)",
                    "asyncio.gather",
                    "type-checked",
                ] {
                    assert!(text.contains(line), "{line}\n{text}");
                }
                assert!(!text.contains("JSON Schema"));
            }
            let note = if visible {
                "Some tools may also appear directly"
            } else {
                "Provider-owned sandbox tools are not exposed separately"
            };
            assert!(instructions.contains(note));
        }
    }
}

#[test]
fn test_parameter_documentation_formats() {
    use ParameterFormat::{Compact, Json};

    let cases = [
        (JSON, vec!["documented", "add_tool"], json!("json")),
        (
            by_tool(&[("documented", Json), ("add_tool", Compact)]),
            vec!["documented"],
            json!({"documented": "json", "add_tool": "compact"}),
        ),
        (
            by_tool(&[("documented", Json)]),
            vec!["documented"],
            json!({"documented": "json"}),
        ),
        (
            by_tool(&[("Documented", Json), ("unused", Json)]),
            vec![],
            json!({"Documented": "json", "unused": "json"}),
        ),
    ];
    for (format, in_json, state) in cases {
        let tools = vec![documented_tool(), add_tool()];
        let whole = tools.iter().filter(|tool| in_json.contains(&tool.name()));
        let whole: Vec<_> = whole.map(parameters).collect();
        let provider = formatted(tools, format);
        for text in [
            description(&provider),
            provider.instructions(false),
            provider.instructions(true),
        ] {
            assert_eq!(schemas(&text), whole);
            assert_eq!(
                text.matches("Parameters (JSON Schema)").count(),
                whole.len()
            );
            assert!(!text.contains("Using JSON Schema because"));
            let line = "- `a` (integer, required): First addend";
            assert_eq!(text.contains(line), !in_json.contains(&"add_tool"));
            let line = "- `query` (string, required): Search text.";
            assert_eq!(text.contains(line), !in_json.contains(&"documented"));
        }
        assert_eq!(provider.state()["tool_description_format"], state);
    }
}

#[test]
fn test_rich_parameter_schema_is_preserved() {
    use ParameterFormat::{Compact, Json};

    let schema = json!({
        "type": "object",
        "properties": {
            "items": {"type": "array", "items": {"$ref": "#/$defs/Entry"}, "minItems": 1},
            "limit": {"type": "integer", "minimum": 1, "default": 2},
        },
        "$defs": {"Entry": {"type": "object", "properties": {"value": {"type": "string"}}}},
        "required": ["items"],
        "additionalProperties": false,
    });
    for (format, is_compact) in [
        (COMPACT, true),
        (JSON, false),
        (by_tool(&[("rich", Compact)]), true),
        (by_tool(&[("rich", Json)]), false),
    ] {
        let rich = schema_tool("rich", "Rich schema.", schema.clone());
        let provider = formatted(vec![rich], format);
        for text in [
            description(&provider),
            provider.instructions(false),
            provider.instructions(true),
        ] {
            assert_eq!(schemas(&text), std::slice::from_ref(&schema));
            let note = "Using JSON Schema because the parameter schema cannot be represented faithfully in compact form.";
            assert_eq!(text.contains(note), is_compact);
        }
    }
}

#[test]
fn test_tool_description_format_validation() {
    // The option is a type here. A setting from JSON has the check.
    for value in [
        json!("unknown"),
        json!("JSON"),
        json!(" compact"),
        json!({"inactive": "invalid"}),
        json!({"inactive": "JSON"}),
        json!(null),
        json!(1),
        json!(false),
        json!(["compact"]),
        json!([["name", "json"]]),
        json!({"name": null}),
        json!({"name": 1}),
        json!({"name": ["json"]}),
    ] {
        let error = DescriptionFormat::try_from(&value).unwrap_err();
        assert!(error.to_string().contains("tool_description_format"));
    }
}

#[test]
fn test_description_format_mapping_is_copied_and_retained_for_dynamic_tools() {
    let json = ParameterFormat::Json;
    let format = by_tool(&[("add_tool", json), ("mul_tool", json)]);
    let provider = formatted(vec![add_tool()], format);
    let (add, mul) = (parameters(&add_tool()), parameters(&mul_tool()));
    let run_tool = provider.tool();
    let before = run_tool.spec().description.clone();
    provider.add_tools([mul_tool()]);
    assert_eq!(schemas(&description(&provider)), [add.clone(), mul]);
    provider.remove_tool("add_tool");
    assert!(!description(&provider).contains("- `add_tool`:"));
    provider.clear_tools();
    assert!(description(&provider).contains("No tools are currently registered."));
    provider.add_tools([add_tool()]);
    assert_eq!(schemas(&description(&provider)), [add]);
    assert_eq!(run_tool.spec().description, before);
}

#[test]
fn test_empty_registry_and_zero_parameter_documentation() {
    for format in [COMPACT, JSON, by_tool(&[])] {
        let is_json = format == JSON;
        let provider = formatted(vec![], format);
        let line = "- No tools are currently registered.";
        assert!(description(&provider).contains(line));
        assert!(provider.instructions(false).contains(line));
        let empty = schema_tool("empty", "", no_arguments());
        provider.add_tools([empty.clone()]);
        for text in [description(&provider), provider.instructions(true)] {
            assert!(text.contains("- `empty`: No description provided."));
            if is_json {
                assert_eq!(schemas(&text), [parameters(&empty)]);
            } else {
                assert!(text.contains("Parameters: none."));
            }
        }
    }
}

#[test]
fn test_dynamic_description_mentions_filesystem_when_mounts_configured() {
    let folder = tempfile::tempdir().unwrap();
    let provider = idle(MontyOptions {
        workspace_root: Some(folder.path().to_owned()),
        ..MontyOptions::default()
    });
    let text = description(&provider);
    assert!(text.contains("Filesystem access is enabled") && text.contains("/input"));
}

#[test]
fn test_dynamic_description_default_mentions_no_filesystem() {
    let text = description(&idle(MontyOptions::default()));
    assert!(text.contains("Filesystem access is unavailable"));
}

#[test]
fn test_instruction_builders_describe_write_caps_and_visible_tools() {
    let folder = tempfile::tempdir().unwrap();
    let mount = FileMount::new(folder.path(), "/work").unwrap();
    let mount = mount.with_mode(MountMode::ReadWrite).with_write_limit(128);
    let (tools, mounts) = ([add_tool()], [mount]);
    let description = describe(&tools, &mounts, &COMPACT);
    let instructions = instructions(&tools, &mounts, &COMPACT, true);
    assert!(description.contains("write cap 128 bytes"));
    assert!(description.contains("Files written to `/work` are returned"));
    let limits = "Capture file-count and byte limits apply across all mounts per execution";
    assert!(description.contains(limits) && instructions.contains(limits));
    assert!(instructions.contains("Some tools may also appear directly"));
}

#[test]
fn test_build_instructions_includes_registered_tools() {
    let text = idle(with_tools(vec![add_tool()])).instructions(false);
    for part in ["add_tool", "execute_code", "asyncio.gather"] {
        assert!(text.contains(part));
    }
}

#[test]
fn test_to_dict_materializes_dynamic_description() {
    let folder = tempfile::tempdir().unwrap();
    let provider = idle(MontyOptions {
        workspace_root: Some(folder.path().to_owned()),
        ..with_tools(vec![add_tool()])
    });
    let json = provider.tool().to_json();
    let text = json["description"].as_str().unwrap();
    assert!(text.contains("add_tool"));
    let root = folder.path().canonicalize().unwrap();
    assert_eq!(provider.state()["workspace_root"], root.to_str().unwrap());
}
