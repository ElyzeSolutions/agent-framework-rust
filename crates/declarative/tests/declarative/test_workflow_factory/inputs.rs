//! The JSON schema of the inputs.

mod test_workflow_factory_input_schema {
    use agent_framework_declarative::WorkflowDefinition;
    use serde_json::{Value, json};

    fn schema(inputs: Value) -> Value {
        let actions = json!([{"kind": "SetValue", "path": "Local.x", "value": 1}]);
        let definition = json!({"name": "test", "inputs": inputs, "actions": actions});
        let definition = WorkflowDefinition::from_value(&definition.into()).unwrap();
        definition.input_schema().unwrap().into()
    }

    /// The required names in the order of the alphabet: a JSON map keeps the order of the author only with a feature of its crate.
    fn required(schema: &Value) -> Vec<&str> {
        let names = schema["required"].as_array().unwrap().iter();
        let mut names: Vec<_> = names.filter_map(Value::as_str).collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn test_inputs_to_json_schema_basic() {
        let mut schema = schema(json!({
            "name": {"type": "string", "description": "The user's name"},
            "age": {"type": "integer", "description": "The user's age"},
        }));
        let expected = json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "The user's name"},
                "age": {"type": "integer", "description": "The user's age"},
            },
        });
        assert_eq!(required(&schema), ["age", "name"]);
        schema.as_object_mut().unwrap().remove("required");
        assert_eq!(schema, expected);
    }

    #[test]
    fn test_inputs_schema_with_optional_field() {
        let schema = schema(json!({
            "required_field": {"type": "string", "required": true},
            "optional_field": {"type": "string", "required": false},
        }));
        assert_eq!(schema["required"], json!(["required_field"]));
    }

    #[test]
    fn test_inputs_schema_with_default_value() {
        let schema = schema(json!({"greeting": {"type": "string", "default": "Hello"}}));
        assert_eq!(schema["properties"]["greeting"]["default"], "Hello");
    }

    #[test]
    fn test_inputs_schema_with_enum() {
        let colors = json!(["red", "green", "blue"]);
        let schema = schema(json!({"color": {"type": "string", "enum": colors}}));
        assert_eq!(schema["properties"]["color"]["enum"], colors);
    }

    #[test]
    fn test_inputs_schema_type_mappings() {
        let types = [
            ("str", "string"),
            ("int", "integer"),
            ("float", "number"),
            ("bool", "boolean"),
            ("list", "array"),
            ("dict", "object"),
        ];
        for (name, expected) in types {
            let schema = schema(json!({"field": {"type": name}}));
            assert_eq!(schema["properties"]["field"]["type"], expected);
        }
    }

    #[test]
    fn test_inputs_schema_simple_format() {
        let schema = schema(json!({"name": "string", "count": "integer"}));
        assert_eq!(schema["properties"]["name"]["type"], "string");
        assert_eq!(schema["properties"]["count"]["type"], "integer");
        assert_eq!(required(&schema), ["count", "name"]);
    }
}
