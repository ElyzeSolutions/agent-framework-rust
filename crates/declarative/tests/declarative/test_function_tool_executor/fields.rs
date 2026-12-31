//! What the fields of the action mean.

mod test_normalize_variable_path {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use crate::support::flow::{Flow, refused};
    use crate::support::tools::gives_value;

    /// A result with this name is in the state at this place.
    async fn goes_to(name: &str, path: &str) {
        let factory = WorkflowFactory::new().tool("one", gives_value("one", |_| json!(1)));
        let action = json!({"kind": "InvokeFunctionTool", "functionName": "one", "output": {"result": name}});
        let ran = Flow::with(factory, json!({"actions": [action]}))
            .run(json!({}))
            .await;
        assert_eq!(ran.get(path), 1, "{name}");
    }

    #[tokio::test]
    async fn test_known_prefix_local() {
        goes_to("Local.myVar", "Local.myVar").await;
    }

    #[tokio::test]
    async fn test_known_prefix_system() {
        goes_to("System.ConversationId", "System.ConversationId").await;
    }

    #[tokio::test]
    async fn test_known_prefix_workflow() {
        goes_to("Workflow.Outputs.x", "Workflow.Outputs.x").await;
        // The inputs are no place for a result, and the definition learns it at once.
        let output = json!({"result": "Workflow.Inputs.x"});
        let action = json!({"kind": "InvokeFunctionTool", "functionName": "one", "output": output});
        let error = refused(&json!({"actions": [action]}));
        assert!(error.to_string().contains("Workflow.Inputs"), "{error}");
    }

    #[tokio::test]
    async fn test_known_prefix_agent() {
        goes_to("Agent.LastResponse", "Agent.LastResponse").await;
    }

    #[tokio::test]
    async fn test_known_prefix_conversation() {
        goes_to("Conversation.topic", "Conversation.topic").await;
    }

    #[tokio::test]
    async fn test_dotted_unknown_prefix() {
        goes_to("mine.myVar", "Custom.mine.myVar").await;
    }

    #[tokio::test]
    async fn test_bare_name_gets_local_prefix() {
        goes_to("weatherResult", "Local.weatherResult").await;
    }

    #[tokio::test]
    async fn test_bare_name_with_underscore() {
        goes_to("my_var", "Local.my_var").await;
    }
}

mod test_non_dict_output_config {
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::tool;
    use serde_json::{Value, json};

    use crate::support::flow::Flow;

    /// The output has no effect: the result shows, and it is in no variable.
    async fn is_ignored(output: Value) {
        let noop = tool("noop", &[], |_| "done".into());
        let action =
            json!({"kind": "InvokeFunctionTool", "functionName": "noop", "output": output});
        let factory = WorkflowFactory::new().tool("noop", noop);
        let ran = Flow::with(factory, json!({"actions": [action]}))
            .run(json!({}))
            .await;
        assert_eq!(ran.outputs(), ["done"]);
        assert_eq!(ran.get("Local"), &json!({}));
    }

    #[tokio::test]
    async fn test_output_as_string_is_ignored() {
        is_ignored(json!("Local.result")).await;
    }

    #[tokio::test]
    async fn test_output_as_list_is_ignored() {
        is_ignored(json!(["Local.result"])).await;
    }
}

mod test_non_dict_arguments {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use crate::support::flow::Flow;
    use crate::support::tools::echo;

    #[tokio::test]
    async fn test_non_dict_arguments_ignored() {
        let (tool, calls) = echo("no_args_needed");
        let factory = WorkflowFactory::new().tool("no_args_needed", tool);
        let action = json!({
            "kind": "InvokeFunctionTool",
            "functionName": "no_args_needed",
            "arguments": "invalid_string_args",
        });
        Flow::with(factory, json!({"actions": [action]}))
            .run(json!({}))
            .await;
        assert_eq!(*calls.lock().unwrap(), [json!({})]);
    }
}

mod test_non_callable_tool {
    use agent_framework_core::Tool;
    use agent_framework_core::types::JsonMap;
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use crate::support::flow::Flow;

    #[tokio::test]
    async fn test_non_callable_stores_error() {
        // A tool of the model service has no code here.
        let search = Tool::service(JsonMap::from_iter([("type".to_owned(), json!("search"))]));
        let factory = WorkflowFactory::new().tool("not_a_func", search);
        let action = json!({
            "kind": "InvokeFunctionTool",
            "functionName": "not_a_func",
            "output": {"result": "Local.result"},
        });
        let ran = Flow::with(factory, json!({"actions": [action]}))
            .run(json!({}))
            .await;
        assert!(ran.get("Local.result.error").is_string(), "{}", ran.state);
        assert_eq!(ran.outputs(), [""; 0]);
    }
}

mod test_missing_function_name_runtime {
    use serde_json::json;

    use crate::support::flow::{after, refused, run};

    #[test]
    fn test_missing_function_name_stores_error_in_result_var() {
        // Here the mistake shows before the workflow runs.
        let action = json!({"kind": "InvokeFunctionTool", "id": "no_name", "output": {"result": "Local.errorResult"}});
        let error = refused(&json!({"actions": [action]}));
        assert!(error.to_string().contains("functionName"), "{error}");
    }

    #[tokio::test]
    async fn test_empty_function_name_with_result_var() {
        let action = json!({
            "kind": "InvokeFunctionTool",
            "id": "empty_name",
            "functionName": "=Local.toolName",
            "output": {"result": "Local.errorResult"},
        });
        let ran = run(after(json!({"Local.toolName": ""}), json!([action]))).await;
        let expected = "Action 'empty_name': functionName expression evaluated to empty";
        assert_eq!(ran.get("Local.errorResult.error"), expected);
    }
}

mod test_state_registry_lookup {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use crate::support::flow::Flow;
    use crate::support::tools::echo;

    #[tokio::test]
    async fn test_tool_not_in_registry_returns_none() {
        let (tool, calls) = echo("other_tool");
        let factory = WorkflowFactory::new().tool("other_tool", tool);
        let action = json!({
            "kind": "InvokeFunctionTool",
            "functionName": "missing",
            "output": {"result": "Local.result"},
        });
        let ran = Flow::with(factory, json!({"actions": [action]}))
            .run(json!({}))
            .await;
        assert_eq!(
            ran.get("Local.result.error"),
            "Function 'missing' not found in registry"
        );
        assert_eq!(calls.lock().unwrap().len(), 0);
    }
}
