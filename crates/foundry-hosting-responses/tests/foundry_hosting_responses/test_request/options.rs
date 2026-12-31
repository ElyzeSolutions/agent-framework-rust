//! The settings of a caller as options of a run.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatOptions, ResponseFormat, Tool, ToolChoice};
use serde_json::{Value, json};

use super::request_with;

fn options(body: Value) -> ChatOptions {
    request_with(body, &[]).options().unwrap()
}

fn assert_refused(body: Value, text: &str) {
    let error = request_with(body, &[]).options().unwrap_err();
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_response_options_normalize_names_and_keep_unconsumed_settings() {
    let body = json!({
        "input": "hello", "model": "caller-model", "temperature": 0, "top_p": null, "max_output_tokens": 42,
        "parallel_tool_calls": false, "instructions": "caller instructions", "metadata": {"source": "caller"},
        "tools": [{"type": "function", "name": "lookup", "parameters": {"type": "object"}}],
        "reasoning": {"effort": "high"}, "text": {"format": {"type": "json_object"}, "verbosity": "low"},
        "extra_body": {"custom": true}, "store": true, "background": false, "stream": true,
        "stream_options": {"include_obfuscation": true}, "conversation": "conversation",
        "previous_response_id": "previous", "agent_session_id": "session",
        "agent_reference": {"type": "agent_reference", "name": "agent"},
    });
    let request = request_with(body.clone(), &[]);
    let options = request.options().unwrap();
    assert_eq!(options.model.as_deref(), Some("caller-model"));
    assert_eq!(options.temperature, Some(0.0));
    assert_eq!(options.top_p, None);
    assert_eq!(options.max_tokens, Some(42));
    assert_eq!(options.allow_multiple_tool_calls, Some(false));
    let instructions = options.instructions.as_ref().unwrap();
    assert_eq!(*instructions, "caller instructions".into());
    assert_eq!(json!(options.metadata), json!({"source": "caller"}));
    let tools: Vec<&str> = options.tools.iter().map(Tool::name).collect();
    assert_eq!(tools, ["lookup"]);
    assert_eq!(options.response_format, Some(ResponseFormat::JsonObject));
    let extra = json!({
        "reasoning": {"effort": "high"}, "text": {"verbosity": "low"}, "extra_body": {"custom": true},
    });
    assert_eq!(json!(options.extra), extra);
    // What the host itself reads is no option of the run.
    assert_eq!((options.store, options.conversation_id), (None, None));
    assert_eq!(json!(*request.raw_request), body);
}

#[test]
fn test_response_options_preserve_tool_choice_constraints() {
    let lookup = json!({"type": "function", "name": "lookup"});
    let allowed =
        |mode: &str, tools: Value| json!({"type": "allowed_tools", "mode": mode, "tools": tools});
    for (wire, expected) in [
        (json!("none"), ToolChoice::NONE),
        (json!("auto"), ToolChoice::AUTO),
        (json!("required"), ToolChoice::REQUIRED),
        (lookup.clone(), ToolChoice::function("lookup")),
        (
            allowed("auto", json!([lookup])),
            ToolChoice::AUTO.only(["lookup"]).unwrap(),
        ),
        (
            allowed("required", json!([])),
            ToolChoice::REQUIRED.only([""; 0]).unwrap(),
        ),
    ] {
        let options = options(json!({"tool_choice": wire}));
        assert_eq!(options.tool_choice, Some(expected));
    }
}

#[test]
fn test_response_options_do_not_weaken_unrepresentable_tool_choices() {
    let tools =
        json!([{"type": "function", "name": "lookup"}, {"type": "mcp", "server_label": "server"}]);
    for choice in [
        json!({"type": "web_search_preview"}),
        json!({"type": "allowed_tools", "mode": "required", "tools": tools}),
    ] {
        assert_refused(
            json!({"input": "hello", "tool_choice": choice}),
            "tool_choice",
        );
    }
}

#[test]
fn test_response_options_translate_json_schema_without_aliasing_raw_request() {
    let schema = json!({"type": "object", "properties": {"answer": {"type": "string"}}});
    let format = json!({"type": "json_schema", "name": "answer", "strict": true, "schema": schema});
    let options = options(json!({"text": {"format": format}}));
    let Some(ResponseFormat::JsonSchema(read)) = options.response_format else {
        panic!("{options:?}");
    };
    assert_eq!((read.name.as_str(), read.strict), ("answer", true));
    assert_eq!(*read.schema, schema);
    assert_eq!(options.extra, JsonMap::new());
}

#[test]
fn test_response_options_reject_conflicting_aliases() {
    let text = json!({"format": {"type": "json_object"}});
    for body in [
        json!({"max_output_tokens": 10, "max_tokens": 20}),
        json!({"parallel_tool_calls": true, "allow_multiple_tool_calls": false}),
        json!({"text": text, "response_format": {"type": "text"}}),
    ] {
        assert_refused(body, "conflicts");
    }
}
