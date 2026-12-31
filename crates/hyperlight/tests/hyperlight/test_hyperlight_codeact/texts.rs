//! What the model reads.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{DescriptionFormat, Instructions, ParameterFormat, Tool};
use agent_framework_hyperlight::parts::{describe, instructions};
use agent_framework_hyperlight::{
    AllowedDomain, FileMount, HyperlightCodeActProvider, HyperlightOptions,
};
use serde_json::{Value, json};

use super::tool::dangerous_compute;
use crate::common::{compute, execute, numbers, provider, turn_of, with_tools};
use crate::helpers::{idle, usual};

const COMPACT: DescriptionFormat = DescriptionFormat::All(ParameterFormat::Compact);
const JSON: DescriptionFormat = DescriptionFormat::All(ParameterFormat::Json);

fn by_tool(formats: &[(&str, ParameterFormat)]) -> DescriptionFormat {
    let formats = formats.iter();
    let formats = formats.map(|(name, format)| ((*name).to_owned(), *format));
    DescriptionFormat::ByTool(formats.collect::<BTreeMap<_, _>>())
}

fn formatted(tools: Vec<Tool>, format: DescriptionFormat) -> HyperlightCodeActProvider {
    idle(HyperlightOptions {
        description_format: format,
        ..with_tools(tools)
    })
}

fn description(provider: &HyperlightCodeActProvider) -> String {
    provider.tool().spec().description.clone()
}

/// The schemas in the text.
fn schemas(text: &str) -> Vec<Value> {
    let blocks = text.split("```json\n").skip(1);
    let blocks = blocks.map(|block| block.split("```").next().unwrap());
    blocks
        .map(|block| serde_json::from_str(block).unwrap())
        .collect()
}

fn schema_tool(name: &str, description: &str, schema: Value) -> Tool {
    Tool::with_schema(name, description, schema, |_: JsonMap, _| async { "" })
}

fn lookup_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Search text"},
            "limit": {"type": "integer", "description": "Maximum results", "default": 10},
            "order": {"type": "string", "enum": ["ascending", "descending"], "default": "ascending"},
        },
        "required": ["query"],
    })
}

fn documented_tool() -> Tool {
    schema_tool("lookup", "Look up an item.", lookup_schema())
}

#[test]
fn test_instruction_builders_cover_mounted_paths_and_workspace_free_filesystem_state() {
    let mount = FileMount::new("Cargo.toml", "data/report.txt").unwrap();
    let description = describe(&[compute()], false, &[mount], &[], &COMPACT);
    assert!(description.contains("Additional mounted paths:\n- `/input/data/report.txt`"));
    assert!(!description.contains("The configured workspace root"));
    // Without a workspace and without mounts, there are no files at all here.
    let description = describe(&[compute()], false, &[], &[], &COMPACT);
    assert!(description.contains("no workspace root or file mounts are configured"));
    let text = instructions(true, true);
    assert!(text.contains("Some tools may also appear directly"));
    assert!(text.contains("For larger artifacts, write them to `/output/<filename>` instead"));
}

#[test]
fn test_execute_code_tool_description_contains_call_tool_guidance() {
    let workspace = tempfile::tempdir().unwrap();
    let domain = AllowedDomain::new("https://api.example.com/v1").unwrap();
    let provider = idle(HyperlightOptions {
        workspace_root: Some(workspace.path().to_owned()),
        file_mounts: vec![FileMount::new("Cargo.toml", "data/data.json").unwrap()],
        allowed_domains: vec![
            domain.with_methods(["get", "post"]).unwrap(),
            AllowedDomain::new("github.com").unwrap(),
        ],
        ..with_tools(vec![compute()])
    });
    let text = description(&provider);
    for part in [
        "call_tool(name, **kwargs)",
        "- `compute`:",
        "The configured workspace root is available under `/input/`.",
        "- `/input/data/data.json`",
        "`/output`",
        "- `api.example.com`: GET, POST.",
        "- `github.com`: all methods allowed by the backend.",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    // The model does not learn where the files are on this computer.
    assert!(!text.contains(workspace.path().to_str().unwrap()));
    assert!(!text.contains("Cargo.toml"));
}

#[test]
fn test_description_format_compact_preserves_parameter_metadata() {
    let json = ParameterFormat::Json;
    for format in [
        COMPACT,
        by_tool(&[]),
        by_tool(&[("lookup", ParameterFormat::Compact)]),
        by_tool(&[("LOOKUP", json)]),
        by_tool(&[("inactive", json)]),
    ] {
        let tool = formatted(vec![documented_tool()], format).tool();
        let text = &tool.spec().description;
        for line in [
            "- `lookup`: Look up an item.",
            "- `query` (string, required): Search text",
            "- `limit` (integer, optional): Maximum results Default: 10.",
            r#"- `order` (string, optional) Allowed values: ["ascending", "descending"]. Default: "ascending"."#,
        ] {
            assert!(text.contains(line), "{line}\n{text}");
        }
        assert!(!text.contains("Parameters (JSON Schema)"));
        assert_eq!(tool.to_json()["description"], **text);
    }
}

#[test]
fn test_description_format_json_preserves_full_schema() {
    let mut rich = lookup_schema();
    rich["additionalProperties"] = json!(false);
    rich["properties"]["filters"] =
        json!({"type": "array", "items": {"type": "integer", "minimum": 1}});
    for schema in [lookup_schema(), rich] {
        for format in [JSON, by_tool(&[("lookup", ParameterFormat::Json)])] {
            let tool = schema_tool("lookup", "", schema.clone());
            let text = description(&formatted(vec![tool], format));
            assert_eq!(schemas(&text), std::slice::from_ref(&schema));
            assert!(text.contains("Parameters (JSON Schema)"));
            assert!(!text.contains("cannot be represented faithfully"));
        }
    }
}

#[test]
fn test_description_format_rich_schema_falls_back_without_mutation() {
    let schema = json!({
        "type": "object",
        "properties": {
            "record": {
                "type": "object",
                "properties": {"ids": {"type": "array", "items": {"type": "integer"}}},
                "required": ["ids"],
            },
        },
        "required": ["record"],
        "additionalProperties": false,
    });
    let provider = idle(with_tools(vec![schema_tool("nested", "", schema.clone())]));
    let text = description(&provider);
    let note = "Using JSON Schema because the parameter schema cannot be represented faithfully in compact form.";
    assert!(text.contains(note));
    assert_eq!(schemas(&text), [schema]);
    assert_eq!(provider.state()["tool_description_format"], "compact");
}

#[test]
fn test_description_format_mixed_mapping_and_dynamic_registration() {
    use ParameterFormat::{Compact, Json};

    let format = by_tool(&[("lookup", Json), ("compute", Compact), ("future", Json)]);
    let provider = formatted(vec![compute()], format);
    let run_tool = provider.tool();
    provider.add_tools([documented_tool(), dangerous_compute()]);
    let text = description(&provider);
    assert_eq!(text.matches("Parameters (JSON Schema)").count(), 1);
    assert!(text.contains("- `a` (integer, required)"));
    assert!(text.contains("- `dangerous_compute`: No description provided."));
    assert!(!run_tool.spec().description.contains("lookup"));
    provider.remove_tool("lookup");
    assert!(!description(&provider).contains("Parameters (JSON Schema)"));
    provider.add_tools([documented_tool()]);
    assert!(description(&provider).contains("Parameters (JSON Schema)"));
    let formats = json!({"lookup": "json", "compute": "compact", "future": "json"});
    assert_eq!(provider.state()["tool_description_format"], formats);
}

#[tokio::test]
async fn test_description_format_provider_run_state_and_snapshot() {
    use ParameterFormat::{Compact, Json};

    for (format, state) in [
        (COMPACT, json!("compact")),
        (JSON, json!("json")),
        (
            by_tool(&[("compute", Json), ("future", Compact)]),
            json!({"compute": "json", "future": "compact"}),
        ),
    ] {
        let is_compact = format == COMPACT;
        let provider = formatted(vec![compute()], format);
        let turn = turn_of(&provider).await;
        let saved: Value = turn.session.get("hyperlight_codeact").unwrap().unwrap();
        assert_eq!(saved["tool_description_format"], state);
        assert_eq!(saved, provider.state());
        let text = &turn.tools[0].spec().description;
        assert_eq!(text.contains("Parameters (JSON Schema)"), !is_compact);
        let [Instructions::Text(instructions)] = &turn.instructions[..] else {
            panic!("{:?}", turn.instructions);
        };
        assert!(!instructions.contains("Parameters (JSON Schema)"));
        assert!(!instructions.contains("compute"));
        provider.clear_tools();
        assert!(text.contains("- `compute`:"));
        assert!(description(&provider).contains("No tools are currently registered"));
    }
}

#[test]
fn test_description_format_rejects_invalid_inputs() {
    // The option is a type here. A setting from JSON has the check.
    for value in [
        json!("verbose"),
        json!("JSON"),
        json!(" compact"),
        json!({"inactive": "verbose"}),
        json!(null),
        json!(1),
        json!(["compact"]),
        json!({"compute": null}),
        json!({"inactive": 1}),
    ] {
        let error = DescriptionFormat::try_from(&value).unwrap_err();
        assert!(error.to_string().contains("tool_description_format"));
    }
}

#[test]
fn test_description_format_defaults_no_tools_and_zero_parameters() {
    let provider = idle(HyperlightOptions::default());
    let text = description(&provider);
    assert!(text.contains("- No tools are currently registered inside the sandbox."));
    assert_eq!(provider.state()["tool_description_format"], "compact");
    let schema = json!({"type": "object", "properties": {}});
    provider.add_tools([schema_tool("noop", "", schema)]);
    let text = description(&provider);
    for part in [
        "- `noop`: No description provided.\n  Parameters: none.",
        "call_tool(name, **kwargs)",
        "arguments only. Do not pass a dict or any other positional arguments",
        "Filesystem access is unavailable",
        "Outbound network access is unavailable",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
}

#[test]
fn test_description_format_does_not_change_runtime_config_or_input_schema() {
    let compact = formatted(vec![compute()], COMPACT);
    let json = formatted(vec![compute()], JSON);
    let tool = compact.tool();
    let schema = &tool.spec().parameters;
    assert_eq!(json.tool().spec().parameters, *schema);
    let code = &schema["properties"]["code"];
    let text = "Python code to execute in an isolated Hyperlight sandbox.";
    assert_eq!(code["description"], text);
    assert_eq!(schema["required"], json!(["code"]));
    assert_eq!(compact.instructions(false), json.instructions(false));
}

#[tokio::test]
async fn test_description_format_reuses_sandbox_cache() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    for format in [COMPACT, JSON] {
        let options = HyperlightOptions {
            description_format: format,
            ..with_tools(vec![numbers("compute", |a, b| a + b)])
        };
        execute(&provider(&sandboxes, options).tool(), "None").await;
    }
    assert_eq!(fake.setups().len(), 1);
    assert_eq!(fake.setups()[0].tools, ["compute"]);
    let steps = fake.steps(1);
    let restored = steps.iter().filter(|step| *step == "restore");
    assert_eq!(restored.count(), 2);
}
