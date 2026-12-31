use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::responses_to_run;
use serde_json::{Value, json};

fn options(field: &str, value: Value, allowed: &AllowedOptions) -> ChatOptions {
    let mut body = agent_framework_core::types::JsonMap::new();
    body.insert("input".to_owned(), json!("hello"));
    body.insert(field.to_owned(), value);
    responses_to_run(&body, allowed).unwrap().options
}

fn choice(value: Value) -> ChatOptions {
    options("tool_choice", value, &AllowedOptions::all())
}

#[test]
fn to_request_info_maps_tool_choice_none_to_chat_tool_mode_none() {
    assert_eq!(choice(json!("none")).tool_choice, Some(ToolChoice::NONE));
}

#[test]
fn to_request_info_maps_tool_choice_auto_to_chat_tool_mode_auto() {
    assert_eq!(choice(json!("auto")).tool_choice, Some(ToolChoice::AUTO));
}

#[test]
fn to_request_info_maps_tool_choice_required_to_require_any() {
    assert_eq!(
        choice(json!("required")).tool_choice,
        Some(ToolChoice::REQUIRED)
    );
}

#[test]
fn to_request_info_maps_specific_function_tool_choice_to_require_specific() {
    let options = choice(json!({"type": "function", "name": "get_weather"}));
    assert_eq!(
        options.tool_choice,
        Some(ToolChoice::function("get_weather"))
    );
}

#[test]
fn to_request_info_maps_unrecognized_tool_choice_to_null() {
    let options = choice(json!("something_else"));
    assert_eq!(options.tool_choice, None);
    // The program can still see it, and so can the model.
    assert_eq!(options.extra["tool_choice"], "something_else");
}

#[test]
fn to_request_info_no_tool_choice_maps_to_null() {
    let options = options("temperature", json!(1), &AllowedOptions::all());
    assert_eq!(options.tool_choice, None);
    assert!(options.extra.is_empty());
}

#[test]
fn to_request_info_preserves_presence_of_unmapped_choice() {
    for value in [
        json!({"type": "file_search"}),
        json!({"name": "lookup"}),
        json!({"type": 2, "name": "lookup"}),
        json!({"type": "function"}),
        json!({"type": "function", "name": 42}),
        json!({"type": "function", "name": ""}),
        json!([]),
    ] {
        let options = choice(value.clone());
        assert_eq!(options.tool_choice, None);
        assert_eq!(options.extra["tool_choice"], value);
    }
}

fn names(tools: &[Tool]) -> Vec<&str> {
    tools.iter().map(Tool::name).collect()
}

#[test]
fn convert_client_function_tools_partitions_mixed_descriptors() {
    let tools = json!([
        {"type": "file_search", "vector_store_ids": ["vs_notes"]},
        {"type": "function", "name": "read_title"},
        {"type": "function", "name": ""},
        {"type": "function", "name": "read_page", "parameters": [], "description": 42, "strict": "true"},
        {"type": "extension"},
    ]);
    let own = options(
        "tools",
        tools.clone(),
        &AllowedOptions::only(["function_tools"]),
    );
    assert_eq!(names(&own.tools), ["read_title", "read_page"]);
    assert_eq!(own.tools[1].spec().parameters["type"], "object");
    assert!(
        !own.tools[1]
            .spec()
            .additional_properties
            .contains_key("strict")
    );
    let all = options("tools", tools, &AllowedOptions::all());
    assert_eq!(all.tools.len(), 5);
}

fn weather() -> Value {
    json!({
        "type": "function",
        "name": "get_weather",
        "description": "Retrieves current weather.",
        "parameters": {
            "type": "object",
            "properties": {"location": {"type": "string"}},
            "required": ["location"],
        },
    })
}

#[test]
fn to_request_info_preserves_function_tool_as_raw_tool() {
    let mut tool = weather();
    tool["strict"] = json!(true);
    let options = options("tools", json!([tool]), &AllowedOptions::all());
    let spec = options.tools[0].spec();
    assert_eq!(options.tools[0].name(), "get_weather");
    assert_eq!(spec.description, "Retrieves current weather.");
    assert_eq!(*spec.parameters, weather()["parameters"]);
    assert_eq!(spec.additional_properties["strict"], true);
}

#[test]
fn convert_client_function_tools_preserves_metadata_and_strict() {
    for strict in [None, Some(false), Some(true)] {
        let mut tool = weather();
        if let Some(strict) = strict {
            tool["strict"] = json!(strict);
        }
        let options = options(
            "tools",
            json!([tool]),
            &AllowedOptions::only(["function_tools"]),
        );
        let [tool] = options.tools.as_slice() else {
            panic!("one tool");
        };
        let spec = tool.spec();
        assert_eq!(spec.description, "Retrieves current weather.");
        assert_eq!(spec.parameters["properties"]["location"]["type"], "string");
        assert_eq!(
            spec.additional_properties
                .get("strict")
                .and_then(Value::as_bool),
            strict
        );
    }
}
