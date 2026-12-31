use agent_framework_core::ToolRunner;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::responses_to_run;
use serde_json::json;

fn body() -> JsonMap {
    let tool = json!({"type": "function", "name": "get_weather", "parameters": {"type": "object"}});
    serde_json::from_value(json!({"input": "Hi", "tools": [tool, tool]})).unwrap()
}

#[test]
fn default_mapping_rejects_client_functions() {
    let run = responses_to_run(&body(), &AllowedOptions::default()).unwrap();
    assert!(run.options.tools.is_empty());
    let strict = AllowedOptions::default().refuse_others();
    assert_eq!(
        responses_to_run(&body(), &strict)
            .unwrap_err()
            .param
            .as_deref(),
        Some("tools")
    );
}

#[test]
fn default_mapping_enabled_forwards_duplicates_without_modifying_request() {
    let allowed = AllowedOptions::only(["function_tools"]).refuse_others();
    let options = responses_to_run(&body(), &allowed).unwrap().options;
    assert_eq!(options.tools.len(), 2);
    for tool in &options.tools {
        assert_eq!(tool.name(), "get_weather");
        assert!(matches!(tool.runner(), ToolRunner::Host));
    }
    assert!(options.tool_choice.is_none() && options.allow_multiple_tool_calls.is_none());
}
