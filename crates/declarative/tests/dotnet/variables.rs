//! The variables of a workflow: set, set in a group, reset and clear.

use serde_json::{Value as Json, json};

use crate::support::flow::{Ran, after, refused, run};

/// Runs one action after these variables have their values.
async fn acted(before: Json, action: Json) -> Ran {
    run(after(before, json!([action]))).await
}

/// Sets `Local.TestVariable`, which has a value already.
async fn set(source: Json, value: Json) -> Json {
    let mut before = json!({"Local.TestVariable": 33});
    before["Local.Source"] = source;
    let action = json!({"kind": "SetVariable", "variable": "Local.TestVariable", "value": value});
    acted(before, action)
        .await
        .get("Local.TestVariable")
        .clone()
}

mod set_variable_executor_test {
    use super::*;

    #[test]
    fn invalid_model() {
        let error = refused(&json!({"actions": [{"kind": "SetVariable", "id": "set"}]}));
        assert_eq!(
            error.to_string(),
            "Failed to build graph-based workflow: Action 'SetVariable' is missing required field 'variable'. \
             Action: set (id, kind)"
        );
    }

    #[tokio::test]
    async fn set_numeric_value_async() {
        assert_eq!(set(Json::Null, json!(42)).await, 42);
    }

    #[tokio::test]
    async fn set_string_value_async() {
        assert_eq!(set(Json::Null, json!("Text")).await, "Text");
    }

    #[tokio::test]
    async fn set_boolean_value_async() {
        assert_eq!(set(Json::Null, json!(true)).await, true);
    }

    #[tokio::test]
    async fn set_boolean_expression_async() {
        assert_eq!(set(Json::Null, json!("=true || false")).await, true);
    }

    #[tokio::test]
    async fn set_number_expression_async() {
        assert_eq!(set(Json::Null, json!("=9 - 3")).await, 6);
    }

    #[tokio::test]
    async fn set_string_expression_async() {
        assert_eq!(
            set(Json::Null, json!("=Concatenate(\"A\", \"B\", \"C\")")).await,
            "ABC"
        );
    }

    #[tokio::test]
    async fn set_boolean_variable_async() {
        assert_eq!(set(json!(true), json!("=Local.Source")).await, true);
    }

    #[tokio::test]
    async fn set_number_variable_async() {
        assert_eq!(set(json!(321), json!("=Local.Source")).await, 321);
    }

    #[tokio::test]
    async fn set_string_variable_async() {
        assert_eq!(set(json!("Test"), json!("=Local.Source")).await, "Test");
    }

    #[tokio::test]
    async fn update_existing_value_async() {
        let action = json!({"kind": "SetVariable", "variable": "Local.VarA", "value": 42});
        let ran = acted(json!({"Local.VarA": 33}), action).await;
        assert_eq!(ran.get("Local.VarA"), 42);
    }
}

mod set_text_variable_executor_test {
    use super::*;

    fn action() -> Json {
        json!({"kind": "SetTextVariable", "variable": "Local.TextVar", "value": "New value"})
    }

    #[tokio::test]
    async fn set_literal_value_async() {
        assert_eq!(
            run(json!([action()])).await.get("Local.TextVar"),
            "New value"
        );
    }

    #[tokio::test]
    async fn update_existing_value_async() {
        let ran = acted(json!({"Local.TextVar": "Old value"}), action()).await;
        assert_eq!(ran.get("Local.TextVar"), "New value");
    }
}

mod set_multiple_variables_executor_test {
    use super::*;

    /// The values after an action that sets all of them.
    async fn all(before: Json, assignments: &[(&str, Json)], expected: Json) {
        let list = assignments.iter();
        let list =
            list.map(|(name, value)| json!({"variable": format!("Local.{name}"), "value": value}));
        let action =
            json!({"kind": "SetMultipleVariables", "assignments": list.collect::<Vec<_>>()});
        let ran = acted(before, action).await;
        for (name, value) in expected.as_object().unwrap() {
            assert_eq!(&ran.get("Local")[name], value, "{name}");
        }
    }

    #[tokio::test]
    async fn set_multiple_variables_async() {
        let given = [
            ("Variable1", json!(42)),
            ("Variable2", json!("Test")),
            ("Variable3", json!(true)),
        ];
        let expected = json!({"Variable1": 42, "Variable2": "Test", "Variable3": true});
        all(json!({}), &given, expected).await;
    }

    #[tokio::test]
    async fn set_multiple_variables_with_expressions_async() {
        let given = [
            ("CalcVariable", json!("=Local.SourceNumber * 2")),
            (
                "ConcatVariable",
                json!("=Concatenate(Local.SourceText, \" World\")"),
            ),
            ("BoolVariable", json!("=Local.SourceNumber > 5")),
        ];
        let expected =
            json!({"CalcVariable": 20, "ConcatVariable": "Hello World", "BoolVariable": true});
        let before = json!({"Local.SourceNumber": 10, "Local.SourceText": "Hello"});
        all(before, &given, expected).await;
    }

    #[tokio::test]
    async fn set_multiple_variables_with_variable_references_async() {
        let given = [
            ("Target1", json!("=Local.Source1")),
            ("Target2", json!("=Local.Source2")),
        ];
        let before = json!({"Local.Source1": 123, "Local.Source2": "Reference"});
        all(
            before,
            &given,
            json!({"Target1": 123, "Target2": "Reference"}),
        )
        .await;
    }

    #[tokio::test]
    async fn set_multiple_variables_with_null_values_async() {
        let given = [
            ("NullVar1", Json::Null),
            ("NormalVar", json!("NotNull")),
            ("NullVar2", Json::Null),
        ];
        let before = json!({"Local.NullVar1": "old"});
        all(
            before,
            &given,
            json!({"NullVar1": null, "NormalVar": "NotNull", "NullVar2": null}),
        )
        .await;
    }

    #[tokio::test]
    async fn set_multiple_variables_update_existing_async() {
        let given = [
            ("ExistingVar1", json!(111)),
            ("ExistingVar2", json!("NewValue")),
            ("NewVar", json!(false)),
        ];
        let before = json!({"Local.ExistingVar1": 999, "Local.ExistingVar2": "OldValue"});
        let expected = json!({"ExistingVar1": 111, "ExistingVar2": "NewValue", "NewVar": false});
        all(before, &given, expected).await;
    }
}

mod reset_variable_executor_test {
    use super::*;

    #[tokio::test]
    async fn reset_defined_value_async() {
        let before = json!({"Local.MyVar1": "Value #1", "Local.MyVar2": "Value #2"});
        let ran = acted(
            before,
            json!({"kind": "ResetVariable", "variable": "Local.MyVar1"}),
        )
        .await;
        assert_eq!(ran.get("Local.MyVar1"), &Json::Null);
        assert_eq!(ran.get("Local.MyVar2"), "Value #2");
    }

    #[tokio::test]
    async fn reset_undefined_value_async() {
        let before = json!({"Local.MyVar1": "Value #1"});
        let ran = acted(
            before,
            json!({"kind": "ResetVariable", "variable": "Local.NoVar"}),
        )
        .await;
        assert_eq!(ran.get("Local.NoVar"), &Json::Null);
        assert_eq!(ran.get("Local.MyVar1"), "Value #1");
    }
}

mod clear_all_variables_executor_test {
    use super::*;

    /// What is left of a variable of the workflow and a global one.
    async fn cleared(variables: &str) -> (Json, Json) {
        let before = json!({"Local.Var": "Old value", "Global.Var": "Old value"});
        let ran = acted(
            before,
            json!({"kind": "ClearAllVariables", "variables": variables}),
        )
        .await;
        (
            ran.get("Local.Var").clone(),
            ran.get("Custom.Global.Var").clone(),
        )
    }

    #[tokio::test]
    async fn clear_global_scope_async() {
        assert_eq!(
            cleared("AllGlobalVariables").await,
            (json!("Old value"), Json::Null)
        );
    }

    #[tokio::test]
    async fn clear_workflow_scope_async() {
        assert_eq!(
            cleared("ConversationScopedVariables").await,
            (Json::Null, json!("Old value"))
        );
    }

    #[tokio::test]
    async fn clear_user_scope_async() {
        let nothing = (json!("Old value"), json!("Old value"));
        assert_eq!(cleared("UserScopedVariables").await, nothing);
    }

    #[tokio::test]
    async fn clear_workflow_history_async() {
        let nothing = (json!("Old value"), json!("Old value"));
        assert_eq!(cleared("ConversationHistory").await, nothing);
    }
}
