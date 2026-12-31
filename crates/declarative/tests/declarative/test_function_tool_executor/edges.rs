mod test_invoke_function_tool_edge_cases {
    use agent_framework_core::Tool;
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, Ran, after, refused, run};
    use crate::support::tools::{echo, gives_value};

    /// Calls the tool `it` with these arguments and this output.
    async fn call(it: Tool, arguments: Value, output: Value) -> Ran {
        let action = json!({
            "kind": "InvokeFunctionTool",
            "functionName": "it",
            "arguments": arguments,
            "output": output,
        });
        let variables = json!({"Local.send": false, "Local.numbers": [1, 2, 3, 4, 5]});
        let actions = after(variables, json!([action]));
        let factory = WorkflowFactory::new().tool("it", it);
        Flow::with(factory, json!({"actions": actions}))
            .run(json!({}))
            .await
    }

    fn double() -> Tool {
        gives_value("it", |arguments| {
            json!(arguments["x"].as_i64().unwrap() * 2)
        })
    }

    #[test]
    fn test_missing_function_name_field_raises_validation_error() {
        let action = json!({"kind": "InvokeFunctionTool", "id": "no_name", "arguments": {}});
        let error = refused(&json!({"actions": [action]})).to_string();
        assert!(
            error.contains("missing required field 'functionName'"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn test_empty_function_name_expression() {
        let ran = run(json!([
            {"kind": "SetValue", "path": "Local.toolName", "value": ""},
            {"kind": "InvokeFunctionTool", "functionName": "=Local.toolName", "arguments": {}},
            {"kind": "SendActivity", "activity": {"text": "Completed"}},
        ]));
        assert_eq!(ran.await.outputs(), ["Completed"]);
    }

    #[tokio::test]
    async fn test_messages_output_configuration() {
        let output = json!({"messages": "Local.toolMessages", "result": "Local.result"});
        let ran = call(double(), json!({"x": 5}), output).await;
        assert_eq!(ran.get("Local.result"), 10);
        let messages = ran.get("Local.toolMessages");
        assert_eq!(messages[0]["role"], "assistant");
        let asked = &messages[0]["contents"][0];
        assert_eq!(
            (&asked["name"], &asked["arguments"]),
            (&json!("it"), &json!("{\"x\":5}"))
        );
        assert_eq!(messages[1]["role"], "tool");
        assert_eq!(messages[1]["contents"][0]["call_id"], asked["call_id"]);
        assert!(messages[1]["contents"][0].to_string().contains("10"));
    }

    #[tokio::test]
    async fn test_function_returning_none() {
        let nothing = gives_value("it", |_| Value::Null);
        let ran = call(nothing, json!({}), json!({"result": "Local.result"})).await;
        assert_eq!(ran.outputs(), [""; 0]);
        assert_eq!(ran.get("Local.result"), &Value::Null);
    }

    #[tokio::test]
    async fn test_function_with_complex_return_type() {
        let data = json!({
            "nested": {"array": [1, 2, 3], "string": "test"},
            "boolean": true,
            "number": 42.5,
        });
        let expected = data.clone();
        let tool = gives_value("it", move |_| data.clone());
        let ran = call(tool, json!({}), json!({"result": "Local.data"})).await;
        assert_eq!(ran.get("Local.data"), &expected);
    }

    #[tokio::test]
    async fn test_function_with_list_argument() {
        let sum = gives_value("it", |arguments| {
            let numbers = arguments["numbers"].as_array().unwrap().iter();
            numbers.filter_map(Value::as_i64).sum::<i64>().into()
        });
        let arguments = json!({"numbers": "=Local.numbers"});
        assert_eq!(call(sum, arguments, json!({})).await.outputs(), ["15"]);
    }

    #[tokio::test]
    async fn test_auto_send() {
        let cases = [
            (json!({}), true),
            (json!({"autoSend": true}), true),
            (json!({"autoSend": false}), false),
            (json!({"autoSend": null}), false),
            (json!({"autoSend": "=true"}), true),
            (json!({"autoSend": "=false"}), false),
            (json!({"autoSend": "=Local.send"}), false),
            (json!({"autoSend": "=Not(Local.send)"}), true),
            (json!({"autoSend": "=Blank()"}), false),
            (json!({"autoSend": "=Local.missing"}), false),
            (json!({"autoSend": "false"}), true),
        ];
        for (mut output, expected) in cases {
            let shown = output.to_string();
            output["result"] = "Local.result".into();
            let tool = gives_value("it", |arguments| arguments["msg"].clone());
            let ran = call(tool, json!({"msg": "hello"}), output).await;
            assert_eq!(
                ran.outputs(),
                vec!["hello"; usize::from(expected)],
                "{shown}"
            );
            assert_eq!(ran.get("Local.result"), "hello");
        }
    }

    #[tokio::test]
    async fn test_function_with_only_result_output() {
        let ran = call(
            double(),
            json!({"x": 21}),
            json!({"result": "Local.doubled"}),
        )
        .await;
        assert_eq!(ran.get("Local.doubled"), 42);
    }

    #[tokio::test]
    async fn test_function_with_only_messages_output() {
        let (tool, _) = echo("it");
        let ran = call(tool, json!({}), json!({"messages": "Local.msgs"})).await;
        assert_eq!(ran.get("Local.msgs").as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_function_string_return() {
        let greet = gives_value("it", |arguments| {
            format!("Hello, {}!", arguments["name"].as_str().unwrap()).into()
        });
        let ran = call(
            greet,
            json!({"name": "World"}),
            json!({"result": "Local.greeting"}),
        )
        .await;
        assert_eq!(ran.get("Local.greeting"), "Hello, World!");
        assert_eq!(ran.outputs(), ["Hello, World!"]);
    }
}

mod test_invoke_function_tool_builder {
    use serde_json::json;

    use crate::support::flow::Flow;

    #[test]
    fn test_executor_registered_in_all_executors() {
        let flow = Flow::of(json!([{"kind": "InvokeFunctionTool", "functionName": "x"}]));
        assert_eq!(flow.ids().len(), 2);
    }

    #[test]
    fn test_builder_creates_tool_executor() {
        let flow =
            Flow::of(json!([{"kind": "InvokeFunctionTool", "id": "my_tool", "functionName": "x"}]));
        assert!(flow.ids().contains(&"my_tool"));
    }
}
