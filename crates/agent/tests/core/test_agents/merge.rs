//! Options of the agent and of the run together, and the names of tools.

use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_core::{ChatOptions, Instructions, Tool, join_tools};
use serde_json::{Value, json};

use crate::support::map;

fn object(name: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(name, "", schema, |_: Value, _| std::future::ready("ok"))
}

fn json_tool(json: Value) -> Tool {
    Tool::service(map(json))
}

fn function(name: &str) -> Tool {
    json_tool(json!({"type": "function", "function": {"name": name}}))
}

fn with_tools(tools: Vec<Tool>) -> ChatOptions {
    ChatOptions {
        tools,
        ..ChatOptions::default()
    }
}

/// Joins the tools as a run does it. The answer has the names.
fn join(base: Vec<Tool>, over: Vec<Tool>) -> Result<Vec<String>, String> {
    let merged = with_tools(base).merge(&with_tools(over));
    let mut tools = Vec::new();
    join_tools(&mut tools, &merged.tools).map_err(|error| {
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        error.message().to_owned()
    })?;
    Ok(tools.iter().map(|tool| tool.name().to_owned()).collect())
}

fn extra(value: Value) -> ChatOptions {
    ChatOptions {
        extra: map(value),
        ..ChatOptions::default()
    }
}

fn with_model(model: &str) -> ChatOptions {
    ChatOptions {
        model: Some(model.to_owned()),
        ..ChatOptions::default()
    }
}

#[test]
fn test_merge_options_basic() {
    let base = extra(json!({"key1": "value1", "key2": "value2"}));
    let over = extra(json!({"key2": "new_value2", "key3": "value3"}));
    let expected = json!({"key1": "value1", "key2": "new_value2", "key3": "value3"});
    assert_eq!(base.merge(&over).extra, map(expected));
}

#[test]
fn test_merge_options_none_values_ignored() {
    let base = ChatOptions {
        temperature: Some(0.5),
        ..ChatOptions::default()
    };
    let over = ChatOptions {
        temperature: None,
        top_p: Some(0.9),
        ..ChatOptions::default()
    };
    let merged = base.merge(&over);
    assert_eq!((merged.temperature, merged.top_p), (Some(0.5), Some(0.9)));
}

#[test]
fn test_merge_options_drops_none_base_values() {
    let base = ChatOptions {
        store: None,
        temperature: Some(0.5),
        ..ChatOptions::default()
    };
    let over = ChatOptions {
        top_p: Some(0.9),
        ..ChatOptions::default()
    };
    let merged = base.merge(&over);
    assert_eq!(merged.store, None);
    assert_eq!((merged.temperature, merged.top_p), (Some(0.5), Some(0.9)));
}

#[test]
fn test_merge_options_runtime_model_overrides_default_model() {
    let merged = with_model("default-model").merge(&with_model("runtime-model"));
    assert_eq!(merged.model.as_deref(), Some("runtime-model"));
}

#[test]
fn test_merge_options_preserves_base_model_without_override() {
    let merged = with_model("preferred-model").merge(&ChatOptions::default());
    assert_eq!(merged.model.as_deref(), Some("preferred-model"));
}

#[test]
fn test_merge_options_tools_combined() {
    let error = join(
        vec![object("tool1")],
        vec![object("tool2"), object("tool1")],
    );
    assert!(error.unwrap_err().contains("Duplicate tool name 'tool1'"));
}

#[test]
fn test_merge_options_dict_tools_combined() {
    let names = join(vec![function("tool_a")], vec![function("tool_b")]);
    assert_eq!(names.unwrap(), ["tool_a", "tool_b"]);
}

#[test]
fn test_merge_options_dict_tools_deduplicates() {
    let over = vec![function("tool_a"), function("tool_b")];
    let error = join(vec![function("tool_a")], over).unwrap_err();
    assert!(error.contains("Duplicate tool name 'tool_a'"));
}

#[test]
fn test_merge_options_mixed_tools_combined() {
    let names = join(vec![object("tool_a")], vec![function("tool_b")]);
    assert_eq!(names.unwrap(), ["tool_a", "tool_b"]);
}

#[test]
fn test_merge_options_mixed_tools_deduplicates() {
    let error = join(vec![object("tool_a")], vec![function("tool_a")]);
    assert!(error.unwrap_err().contains("Duplicate tool name 'tool_a'"));
}

#[test]
fn test_merge_options_nameless_tools_not_deduplicated() {
    let nameless = || vec![json_tool(json!({"type": "function"}))];
    assert_eq!(join(nameless(), nameless()).unwrap().len(), 2);
}

#[test]
fn test_merge_options_same_tool_object_kept_once() {
    let tool = object("tool_a");
    let names = join(vec![tool.clone()], vec![tool]);
    assert_eq!(names.unwrap(), ["tool_a"]);
}

#[test]
fn test_get_tool_name_dict_no_function_key() {
    assert_eq!(json_tool(json!({"type": "function"})).name(), "");
}

#[test]
fn test_get_tool_name_dict_function_not_dict() {
    assert_eq!(json_tool(json!({"function": "not_a_dict"})).name(), "");
}

#[test]
fn test_get_tool_name_dict_function_no_name() {
    let tool = json_tool(json!({"function": {"description": "does stuff"}}));
    assert_eq!(tool.name(), "");
}

#[test]
fn test_get_tool_name_valid_dict() {
    assert_eq!(function("my_tool").name(), "my_tool");
}

#[test]
fn test_get_tool_name_valid_object() {
    assert_eq!(object("my_tool").name(), "my_tool");
}

#[test]
fn test_merge_options_logit_bias_merged() {
    let bias = |token: &str, value| ChatOptions {
        logit_bias: [(token.to_owned(), value)].into(),
        ..ChatOptions::default()
    };
    let merged = bias("token1", 1.0).merge(&bias("token2", 2.0));
    let expected = [("token1".to_owned(), 1.0), ("token2".to_owned(), 2.0)];
    assert_eq!(merged.logit_bias, expected.into());
}

#[test]
fn test_merge_options_metadata_merged() {
    let metadata = |value| ChatOptions {
        metadata: map(value),
        ..ChatOptions::default()
    };
    let base = metadata(json!({"key1": "value1"}));
    let merged = base.merge(&metadata(json!({"key2": "value2"})));
    let expected: JsonMap = map(json!({"key1": "value1", "key2": "value2"}));
    assert_eq!(merged.metadata, expected);
}

fn instructions(instructions: Instructions) -> ChatOptions {
    ChatOptions {
        instructions: Some(instructions),
        ..ChatOptions::default()
    }
}

#[test]
fn test_merge_options_instructions_concatenated() {
    let base = instructions("First instruction.".into());
    let merged = base.merge(&instructions("Second instruction.".into()));
    let expected = "First instruction.\nSecond instruction.".into();
    assert_eq!(merged.instructions, Some(expected));
}

#[test]
fn test_merge_options_preserves_structured_instructions() {
    let block = json!({"type": "text", "text": "Stable.", "block_options": {"pinned": true}});
    let base = instructions(Instructions::Parts(vec![block.clone()]));
    let merged = base.merge(&instructions("Run-level instructions".into()));
    let expected = Instructions::Parts(vec![block, "Run-level instructions".into()]);
    assert_eq!(merged.instructions, Some(expected));
}
