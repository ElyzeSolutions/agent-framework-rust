//! Saving and loading a tool.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext, ToolRunner};
use serde_json::json;

use super::{Numbers, call};

#[tokio::test]
async fn test_tool_serialization() {
    async fn subtract(numbers: Numbers, _: ToolContext) -> i64 {
        numbers.x - numbers.y
    }
    let tool = Tool::with_context("serialize_test", "A test tool for serialization", subtract);

    let tool_parameters = Arc::clone(&tool.spec().parameters);
    let saved = tool.to_json();
    assert_eq!(saved["type"], "function_tool");
    assert_eq!(saved["name"], "serialize_test");
    assert_eq!(saved["description"], "A test tool for serialization");
    let mut schema = saved["input_model"].clone();
    schema.as_object_mut().unwrap().remove("title");
    assert_eq!(
        schema,
        json!({
            "properties": {"x": {"type": "integer"}, "y": {"type": "integer"}},
            "required": ["x", "y"],
            "type": "object",
        })
    );

    let restored = Tool::from_json(&saved).unwrap().with_function(subtract);
    assert_eq!(restored.name(), "serialize_test");
    assert_eq!(restored.spec().description, "A test tool for serialization");
    assert_eq!(restored.spec().parameters, tool_parameters);
    assert_eq!(
        call(&restored, json!({"x": 10, "y": 4})).await.unwrap(),
        "6"
    );

    // The program finds the code by the name of the tool.
    let tool = Tool::from_json(&saved).unwrap();
    let restored = match tool.name() {
        "serialize_test" => tool.with_function(subtract),
        name => panic!("no code for {name}"),
    };
    assert_eq!(restored.name(), "serialize_test");
    assert_eq!(restored.spec().description, "A test tool for serialization");
    assert_eq!(restored.spec().parameters, tool_parameters);
    assert_eq!(
        call(&restored, json!({"x": 10, "y": 4})).await.unwrap(),
        "6"
    );
}

#[tokio::test]
async fn test_tool_serialization_with_json_schema_input_model() {
    let schema = json!({
        "type": "object",
        "properties": {"city": {"type": "string"}},
        "required": ["city"],
    });
    let weather = async |arguments: JsonMap, _| {
        format!(
            "Sunny in {}",
            arguments["city"].as_str().unwrap_or_default()
        )
    };
    for has_code in [true, false] {
        let mut tool = Tool::declaration("get_weather", "Get the weather", schema.clone());
        if has_code {
            tool = tool.with_function(weather);
        }
        let saved = tool.to_json();
        assert_eq!(saved["input_model"], schema);

        let mut restored = Tool::from_json(&saved).unwrap();
        assert!(matches!(restored.runner(), ToolRunner::Host));
        assert_eq!(*restored.spec().parameters, schema);
        if has_code {
            restored = restored.with_function(weather);
            let text = call(&restored, json!({"city": "Bern"})).await.unwrap();
            assert_eq!(text, "Sunny in Bern");
        }
    }
}
