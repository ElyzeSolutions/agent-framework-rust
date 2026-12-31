mod test_invoke_function_tool_executor {
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::{failing_tool, tool};
    use serde_json::json;

    use crate::support::flow::Flow;
    use crate::support::tools::{echo, gives_value};

    #[tokio::test]
    async fn test_basic_sync_function_invocation() {
        let weather = gives_value(
            "get_weather",
            |arguments| json!({"temp": 72, "unit": arguments["unit"], "location": arguments["location"]}),
        );
        let factory = WorkflowFactory::new().tool("get_weather", weather);
        let flow = Flow::with(
            factory,
            json!({"actions": [
                {"kind": "SetValue", "path": "Local.city", "value": "Seattle"},
                {
                    "kind": "InvokeFunctionTool",
                    "functionName": "get_weather",
                    "arguments": {"location": "=Local.city", "unit": "C"},
                    "output": {"result": "Local.weatherData", "autoSend": false},
                },
                {"kind": "SendActivity", "activity": {"text": "=Local.weatherData.location"}},
                {"kind": "SendActivity", "activity": {"text": "=Local.weatherData.unit"}},
            ]}),
        );
        assert_eq!(flow.run(json!({})).await.outputs(), ["Seattle", "C"]);
    }

    #[tokio::test]
    async fn test_async_function_invocation() {
        let (fetch, calls) = echo("fetch_data");
        let factory = WorkflowFactory::new().tool("fetch_data", fetch);
        let url = "https://example.com/api";
        let flow = Flow::with(
            factory,
            json!({"actions": [
                {
                    "kind": "InvokeFunctionTool",
                    "functionName": "fetch_data",
                    "arguments": {"url": url},
                    "output": {"result": "Local.response"},
                },
                {"kind": "SendActivity", "activity": {"text": "=Local.response.url"}},
            ]}),
        );
        let shown = format!("{{\"url\":\"{url}\"}}");
        assert_eq!(flow.run(json!({})).await.outputs(), [shown.as_str(), url]);
        assert_eq!(*calls.lock().unwrap(), [json!({"url": url})]);
    }

    #[tokio::test]
    async fn test_expression_function_name() {
        let factory = WorkflowFactory::new()
            .tool("tool_a", tool("tool_a", &[], |_| "result_a".into()))
            .tool("tool_b", tool("tool_b", &[], |_| "result_b".into()));
        let flow = Flow::with(
            factory,
            json!({"actions": [
                {"kind": "SetValue", "path": "Local.toolName", "value": "tool_b"},
                {
                    "kind": "InvokeFunctionTool",
                    "functionName": "=Local.toolName",
                    "arguments": {},
                    "output": {"result": "Local.result"},
                },
            ]}),
        );
        assert_eq!(flow.run(json!({})).await.outputs(), ["result_b"]);
    }

    #[tokio::test]
    async fn test_function_not_found() {
        let flow = Flow::of(json!([
            {
                "kind": "InvokeFunctionTool",
                "functionName": "nonexistent_function",
                "output": {"result": "Local.result"},
            },
            {"kind": "SendActivity", "activity": {"text": "=Local.result.error"}},
        ]));
        let expected = "Function 'nonexistent_function' not found in registry";
        assert_eq!(flow.run(json!({})).await.outputs(), [expected]);
    }

    #[tokio::test]
    async fn test_function_execution_error() {
        let failing = failing_tool("failing_function", "Intentional test error");
        let factory = WorkflowFactory::new().tool("failing_function", failing);
        let flow = Flow::with(
            factory,
            json!({"actions": [
                {
                    "kind": "InvokeFunctionTool",
                    "functionName": "failing_function",
                    "output": {"result": "Local.result", "messages": "Local.messages"},
                },
                {"kind": "SendActivity", "activity": {"text": "=Local.result.error"}},
            ]}),
        );
        let ran = flow.run(json!({})).await;
        assert_eq!(ran.outputs().len(), 1);
        assert!(ran.outputs()[0].contains("Intentional test error"));
        assert_eq!(ran.get("Local.messages"), &json!([]));
    }

    #[tokio::test]
    async fn test_function_with_no_output_config() {
        let increment = tool("increment", &[], |_| "1".into());
        let factory = WorkflowFactory::new().tool("increment", increment.clone());
        let flow = Flow::with(
            factory,
            json!({"actions": [
                {"kind": "InvokeFunctionTool", "functionName": "increment", "arguments": {}},
                {"kind": "SendActivity", "activity": {"text": "Done"}},
            ]}),
        );
        assert_eq!(flow.run(json!({})).await.outputs(), ["1", "Done"]);
        assert_eq!(increment.call_count(), 1);
    }
}

mod test_invoke_function_tool_with_workflow_factory {
    use std::num::NonZeroU32;

    use agent_framework_core::types::{Content, JsonMap, Result};
    use agent_framework_core::{ArgumentError, BoxFuture, ToolContext};
    use agent_framework_core::{Tool, ToolBody, ToolError, ToolRunner, ToolSpec};
    use agent_framework_declarative::{ToolApprovalRequest, ToolApprovalResponse, WorkflowFactory};
    use agent_framework_testkit::in_time;
    use serde_json::{Value, json};

    use crate::support::flow::Flow;
    use crate::support::tools::gives_value;

    /// A tool with a rule of its own for the argument.
    struct Validated;

    impl ToolBody for Validated {
        fn check(&self, spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
            let mut arguments = spec.check(arguments)?;
            let value = arguments["value"].as_str().unwrap_or_default().trim();
            if !["allowed", "fail"].contains(&value) {
                let rule = "has a wrong value: Value is not allowed";
                return Err(ArgumentError::new("value", rule, ""));
            }
            let value = Value::from(value);
            arguments.insert("value".into(), value);
            Ok(arguments)
        }

        fn call(
            &self,
            _: JsonMap,
            _: ToolContext,
        ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
            // This is the form for a model. A workflow takes the value.
            Box::pin(std::future::ready(Ok(vec!["parsed result".into()])))
        }

        fn call_raw(
            &self,
            arguments: JsonMap,
            _: ToolContext,
        ) -> BoxFuture<'_, Result<Value, ToolError>> {
            let failed = arguments["value"] == "fail";
            let result = if failed {
                Err(ToolError::message("Tool execution failed"))
            } else {
                Ok(arguments.into())
            };
            Box::pin(std::future::ready(result))
        }
    }

    fn validated() -> Tool {
        let schema = json!({
            "type": "object",
            "properties": {"value": {"type": "string"}},
            "required": ["value"],
        });
        let spec = ToolSpec::new(
            "validated_tool",
            "Validate inputs before executing.",
            schema,
        );
        Tool::from_parts(spec, ToolRunner::Local(std::sync::Arc::new(Validated)))
    }

    fn calls(tool: &Tool) -> Flow {
        let factory = WorkflowFactory::new().tool("validated_tool", tool.clone());
        Flow::with(
            factory,
            json!({
                "name": "registered_tool_validation",
                "inputs": {"value": {"type": "string"}},
                "actions": [{
                    "kind": "InvokeFunctionTool",
                    "functionName": "validated_tool",
                    "requireApproval": false,
                    "arguments": {"value": "=Workflow.Inputs.value"},
                    "output": {"result": "Local.result", "autoSend": false},
                }],
            }),
        )
    }

    #[tokio::test]
    async fn test_registered_tool_input_validation() {
        for needs_approval in [false, true] {
            for value in ["blocked", " allowed "] {
                let mut tool = validated();
                if needs_approval {
                    tool = tool.needs_approval();
                }
                let flow = calls(&tool);
                let mut ran = flow.run(json!({"value": value})).await;
                let questions = ran.requests::<ToolApprovalRequest>();
                assert_eq!(questions.len(), usize::from(needs_approval));
                if let Some(question) = questions.first() {
                    assert_eq!(tool.call_count(), 0);
                    let answer = ToolApprovalResponse::approve();
                    ran = flow.answer(&question.request_id, answer).await;
                }
                if value == "blocked" {
                    assert_eq!(tool.call_count(), 0);
                    let error = ran.get("Local.result.error").as_str().unwrap();
                    assert!(error.contains("Value is not allowed"), "{error}");
                } else {
                    assert_eq!(tool.call_count(), 1);
                    assert_eq!(ran.get("Local.result"), &json!({"value": "allowed"}));
                }
            }
        }
    }

    #[tokio::test]
    async fn test_registered_tool_invocation_limits() {
        for (value, first, second) in [
            ("fail", "Tool execution failed", "exception"),
            ("allowed", "", "invocation"),
        ] {
            let one = NonZeroU32::MIN;
            let tool = match value {
                "fail" => validated().max_failures(one),
                _ => validated().max_calls(one),
            };
            let flow = calls(&tool);
            let ran = flow.run(json!({"value": value})).await;
            let error = ran.get("Local.result.error").as_str().unwrap_or_default();
            assert_eq!(error, first);
            // The limit holds for the life of the tool, so the next run gets nothing.
            let ran = flow.run(json!({"value": value})).await;
            let error = ran.get("Local.result.error").as_str().unwrap();
            assert!(error.contains(second), "{error}");
            assert_eq!(tool.call_count(), 1);
            assert_eq!(tool.failure_count(), u32::from(value == "fail"));
        }
    }

    #[tokio::test]
    async fn test_register_tool_method() {
        let multiply = gives_value("multiply", |arguments| {
            json!(arguments["a"].as_i64().unwrap() * arguments["b"].as_i64().unwrap())
        });
        let yaml = "name: factory_tool_test\nactions:\n  - kind: InvokeFunctionTool\n    functionName: multiply\n    arguments:\n      a: 6\n      b: 7\n    output:\n      result: Local.product\n  - kind: SendActivity\n    activity:\n      text: =Local.product\n";
        let factory = WorkflowFactory::new().tool("multiply", multiply);
        let workflow = factory.workflow_from_yaml(yaml).unwrap();
        let result = in_time(workflow.run(json!({})).into_future())
            .await
            .unwrap();
        assert_eq!(result.outputs::<String>(), ["42", "42"]);
    }

    #[tokio::test]
    async fn test_fluent_registration() {
        let number = |arguments: &JsonMap, name: &str| arguments[name].as_i64().unwrap();
        let add = move |one: &JsonMap| json!(number(one, "a") + number(one, "b"));
        let subtract = move |one: &JsonMap| json!(number(one, "a") - number(one, "b"));
        let factory = WorkflowFactory::new()
            .tool("add", gives_value("add", add))
            .tool("subtract", gives_value("subtract", subtract));
        let call = |name: &str| json!({"kind": "InvokeFunctionTool", "functionName": name, "arguments": {"a": 10, "b": 5}});
        let flow = Flow::with(factory, json!({"actions": [call("add"), call("subtract")]}));
        assert_eq!(flow.run(json!({})).await.outputs(), ["15", "5"]);
    }
}
