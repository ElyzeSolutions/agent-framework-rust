mod test_basic_executors_coverage {
    use serde_json::{Value, json};

    use crate::support::flow::{after, run};

    /// What one activity shows after these variables.
    async fn shows(variables: Value, activity: Value, expected: &str) {
        let send = json!([{"kind": "SendActivity", "activity": activity}]);
        let ran = run(after(variables, send)).await;
        assert_eq!(ran.outputs(), [expected]);
    }

    #[tokio::test]
    async fn test_set_variable_executor() {
        let action =
            json!({"kind": "SetVariable", "variable": "Local.result", "value": "test value"});
        assert_eq!(run(json!([action])).await.get("Local.result"), "test value");
    }

    #[tokio::test]
    async fn test_set_value_executor_with_variable_field() {
        for variable in [json!("Local.target"), json!({"path": "Local.target"})] {
            let action = json!({"kind": "SetValue", "variable": variable, "value": "test value"});
            assert_eq!(run(json!([action])).await.get("Local.target"), "test value");
        }
    }

    #[tokio::test]
    async fn test_set_value_executor_path_wins_over_variable() {
        let action =
            json!({"kind": "SetValue", "path": "Local.a", "variable": "Local.b", "value": "v"});
        let ran = run(json!([action])).await;
        assert_eq!(ran.get("Local"), &json!({"a": "v"}));
    }

    #[tokio::test]
    async fn test_set_variable_executor_with_nested_variable() {
        let action =
            json!({"kind": "SetVariable", "variable": {"path": "Local.nested"}, "value": 42});
        assert_eq!(run(json!([action])).await.get("Local.nested"), 42);
    }

    #[tokio::test]
    async fn test_set_text_variable_executor() {
        let action =
            json!({"kind": "SetTextVariable", "variable": "Local.greeting", "text": "=Local.name"});
        let ran = run(after(json!({"Local.name": "World"}), json!([action]))).await;
        assert_eq!(ran.get("Local.greeting"), "World");
    }

    #[tokio::test]
    async fn test_set_multiple_variables_executor() {
        let ran = run(json!([{
            "kind": "SetMultipleVariables",
            "assignments": [
                {"variable": "Local.a", "value": 1},
                {"variable": {"path": "Local.b"}, "value": 2},
                {"path": "Local.c", "value": 3},
            ],
        }]));
        assert_eq!(ran.await.get("Local"), &json!({"a": 1, "b": 2, "c": 3}));
    }

    #[tokio::test]
    async fn test_reset_variable_executor() {
        let action = json!({"kind": "ResetVariable", "variable": "Local.myVar"});
        let ran = run(after(json!({"Local.myVar": "some value"}), json!([action]))).await;
        assert_eq!(ran.get("Local.myVar"), &Value::Null);
    }

    #[tokio::test]
    async fn test_clear_all_variables_executor() {
        let action = json!({"kind": "ClearAllVariables"});
        let ran = run(after(json!({"Local.a": 1, "Local.b": 2}), json!([action]))).await;
        assert_eq!(ran.get("Local"), &json!({}));
    }

    #[tokio::test]
    async fn test_send_activity_with_authored_greeting() {
        let activities = [
            json!("Hello, {Local.name}!"),
            json!({"text": "Hello, {Local.name}!"}),
            json!("=\"Hello, \" & Local.name & \"!\""),
            json!({"text": "=\"Hello, \" & Local.name & \"!\""}),
        ];
        for activity in activities {
            shows(json!({"Local.name": "Alice"}), activity, "Hello, Alice!").await;
        }
    }

    #[tokio::test]
    async fn test_send_activity_with_string_activity() {
        shows(json!({}), json!("Plain text message"), "Plain text message").await;
    }

    #[tokio::test]
    async fn test_send_activity_with_expression() {
        let variables = json!({"Local.msg": "Dynamic message"});
        shows(variables, json!("=Local.msg"), "Dynamic message").await;
    }

    #[tokio::test]
    async fn test_send_activity_preserves_expression_result() {
        let message = "Keep {Local.marker} as text.";
        for activity in [json!("=Local.msg"), json!({"text": "=Local.msg"})] {
            let variables = json!({"Local.msg": message, "Local.marker": "fixture value"});
            shows(variables, activity, message).await;
        }
    }
}
