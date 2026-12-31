mod test_agent_executors_coverage {
    use std::sync::Arc;

    use agent_framework_declarative::{AgentExternalInputRequest, WorkflowFactory};
    use serde_json::{Value, json};

    use crate::support::agents::Scripted;
    use crate::support::flow::{Flow, Ran, after};

    /// Calls the agent `Test` after these variables, and the agent itself.
    async fn call(
        input: Value,
        variables: Value,
        fields: Value,
        says: &str,
    ) -> (Ran, Arc<Scripted>) {
        let agent = Scripted::saying(says);
        let mut action = json!({"kind": "InvokeAzureAgent", "agent": "Test"});
        let own = action.as_object_mut().unwrap();
        own.extend(fields.as_object().unwrap().clone());
        let factory = WorkflowFactory::new().shared_agent("Test", agent.shared());
        let actions = after(variables, json!([action]));
        let flow = Flow::with(factory, json!({"actions": actions}));
        (flow.run(input).await, agent)
    }

    /// The text that the agent gets.
    async fn input_of(input: Value, variables: Value, fields: Value) -> String {
        let (_, agent) = call(input, variables, fields, "ok").await;
        agent.input(0).pop().unwrap()
    }

    /// The name of the agent that runs for these fields.
    async fn name_of(fields: Value, name: &str) {
        let agent = Scripted::saying("hi");
        let factory = WorkflowFactory::new().shared_agent(name, agent.shared());
        let mut action = json!({"kind": "InvokeAzureAgent"});
        let own = action.as_object_mut().unwrap();
        own.extend(fields.as_object().unwrap().clone());
        let speaker = json!({"next_speaker": {"answer": name}});
        let variables = json!({"Local.SelectedAgent": name, "Local.ManagerResult": speaker});
        let actions = after(variables, json!([action]));
        let ran = Flow::with(factory, json!({"actions": actions}))
            .run(json!({}))
            .await;
        assert_eq!(ran.get("Agent.name"), name);
        assert_eq!(agent.requests().len(), 1);
    }

    #[tokio::test]
    async fn test_normalize_variable_path_all_cases() {
        let cases = [
            ("Local.MyVar", "Local.MyVar"),
            ("System.ConvId", "System.ConvId"),
            ("Workflow.Outputs.result", "Workflow.Outputs.result"),
            ("simpleVar", "Local.simpleVar"),
        ];
        for (written, path) in cases {
            let fields = json!({"output": {"responseObject": written}});
            let (ran, _) = call(json!({}), json!({}), fields, "hi").await;
            assert_eq!(ran.get(path), "hi", "{written}");
        }
        let fields = json!({"output": {"responseObject": "custom.existing"}});
        let (ran, _) = call(json!({}), json!({}), fields, "hi").await;
        assert_eq!(ran.get("Custom.custom.existing"), "hi", "{}", ran.state);
    }

    #[tokio::test]
    async fn test_agent_executor_with_agent_from_registry() {
        name_of(json!({"agent": "RegistryAgent"}), "RegistryAgent").await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_string() {
        name_of(json!({"agent": "MyAgent"}), "MyAgent").await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_dict() {
        name_of(json!({"agent": {"name": "NestedAgent"}}), "NestedAgent").await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_legacy() {
        name_of(json!({"agentName": "LegacyAgent"}), "LegacyAgent").await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_string_expression() {
        name_of(json!({"agent": "=Local.SelectedAgent"}), "DynamicAgent").await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_dict_expression() {
        let name = "=Local.ManagerResult.next_speaker.answer";
        name_of(json!({"agent": {"name": name}}), "WeatherAgent").await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_legacy_expression() {
        name_of(
            json!({"agentName": "=Local.SelectedAgent"}),
            "ResolvedAgent",
        )
        .await;
    }

    #[tokio::test]
    async fn test_agent_executor_get_agent_name_expression_returns_none() {
        let fields = json!({"agent": {"name": "=Local.UndefinedVar"}});
        let (ran, agent) = call(json!({}), json!({}), fields, "hi").await;
        assert_eq!(agent.requests().len(), 0);
        assert_eq!(ran.outputs(), [""; 0]);
    }

    #[tokio::test]
    async fn test_agent_executor_get_input_config_simple() {
        let fields = json!({"input": "simple string input"});
        assert_eq!(
            input_of(json!({}), json!({}), fields).await,
            "simple string input"
        );
    }

    #[tokio::test]
    async fn test_agent_executor_get_input_config_full() {
        let input = json!({
            "arguments": {"param1": "=Local.value"},
            "messages": "=Local.question",
            "externalLoop": {"when": "=Local.needsMore", "maxIterations": 50},
        });
        let variables =
            json!({"Local.value": 7, "Local.question": "Why?", "Local.needsMore": true});
        let (ran, agent) = call(json!({}), variables, json!({"input": input}), "ok").await;
        assert_eq!(agent.input(0), ["param1: 7\nWhy?"]);
        assert_eq!(ran.requests::<AgentExternalInputRequest>().len(), 1);
    }

    #[tokio::test]
    async fn test_agent_executor_get_output_config_simple() {
        let fields = json!({"resultProperty": "Local.result"});
        let (ran, _) = call(json!({}), json!({}), fields, "hi").await;
        assert_eq!(ran.get("Local"), &json!({"result": "hi"}));
        assert_eq!(ran.outputs(), ["hi"]);
    }

    #[tokio::test]
    async fn test_agent_executor_get_output_config_full() {
        let output = json!({
            "messages": "Local.ResponseMessages",
            "responseObject": "Local.ParsedResponse",
            "property": "Local.result",
            "autoSend": false,
        });
        let says = "{\"ok\": true}";
        let (ran, _) = call(json!({}), json!({}), json!({"output": output}), says).await;
        assert_eq!(ran.get("Local.ResponseMessages")[0]["text"], says);
        assert_eq!(ran.get("Local.ParsedResponse"), &json!({"ok": true}));
        assert_eq!(ran.get("Local.result"), says);
        assert_eq!(ran.outputs(), [""; 0]);
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_from_string_messages() {
        let fields = json!({"input": {"messages": "=Local.userInput"}});
        let variables = json!({"Local.userInput": "Hello agent!"});
        assert_eq!(input_of(json!({}), variables, fields).await, "Hello agent!");
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_from_message_list() {
        let messages = json!([
            {"role": "user", "content": "First"},
            {"role": "assistant", "content": "Response"},
            {"role": "user", "content": "Last message"},
        ]);
        let fields = json!({"input": {"messages": "=Local.history"}});
        let variables = json!({"Local.history": messages});
        assert_eq!(input_of(json!({}), variables, fields).await, "Last message");
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_from_message_with_text_attr() {
        let fields = json!({"input": {"messages": "=Local.messages"}});
        let variables = json!({"Local.messages": [{"text": "From attribute"}]});
        assert_eq!(
            input_of(json!({}), variables, fields).await,
            "From attribute"
        );
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_fallback_chain() {
        let text = input_of(json!({"query": "workflow input"}), json!({}), json!({})).await;
        assert_eq!(text, "workflow input");
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_arguments_only_skips_implicit_fallback() {
        let variables = json!({
            "System.LastMessage": {"Text": "prior agent response", "Id": "1"},
            "Local.input": "turn input",
        });
        let fields = json!({"input": {"arguments": {"IssueDescription": "Printer jammed"}}});
        let text = input_of(json!({"query": "workflow input"}), variables, fields).await;
        assert_eq!(text, "IssueDescription: Printer jammed");
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_includes_arguments_only() {
        let arguments = json!({
            "IssueDescription": "The printer on the 3rd floor is jammed.",
            "AttemptedResolutionSteps": "Restarted the printer twice.",
        });
        let fields = json!({"input": {"arguments": arguments}});
        let text = input_of(json!({}), json!({}), fields).await;
        assert!(text.contains("IssueDescription: The printer on the 3rd floor is jammed."));
        assert!(text.contains("AttemptedResolutionSteps: Restarted the printer twice."));
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_combines_arguments_and_messages() {
        let input = json!({
            "arguments": {"IssueDescription": "Printer jammed"},
            "messages": "=Local.userInput",
        });
        let variables = json!({"Local.userInput": "Please help with this ticket."});
        let text = input_of(json!({}), variables, json!({"input": input})).await;
        assert_eq!(
            text,
            "IssueDescription: Printer jammed\nPlease help with this ticket."
        );
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_evaluates_argument_expressions() {
        let fields = json!({"input": {"arguments": {"IssueDescription": "=Local.issue"}}});
        let text = input_of(json!({}), json!({"Local.issue": "Network outage"}), fields).await;
        assert_eq!(text, "IssueDescription: Network outage");
    }

    #[tokio::test]
    async fn test_agent_executor_build_input_text_from_system_last_message() {
        let variables = json!({"System.LastMessage": {"Text": "From last message"}});
        assert_eq!(
            input_of(json!({}), variables, json!({})).await,
            "From last message"
        );
    }

    #[tokio::test]
    async fn test_agent_executor_missing_agent_name() {
        // The name is empty only when the workflow runs, so the workflow goes on.
        let actions = json!([
            {"kind": "InvokeAzureAgent", "agent": {}},
            {"kind": "SendActivity", "activity": "after"},
        ]);
        assert_eq!(Flow::of(actions).run(json!({})).await.outputs(), ["after"]);
    }

    #[tokio::test]
    async fn test_agent_executor_with_working_agent() {
        let fields = json!({"resultProperty": "Local.result"});
        let variables = json!({"Local.input": "User query"});
        let (ran, agent) = call(json!({}), variables, fields, "Agent response").await;
        assert_eq!(agent.input(0), ["User query"]);
        assert_eq!(ran.get("Local.result"), "Agent response");
        assert_eq!(ran.get("Agent.response"), "Agent response");
        assert_eq!(ran.get("Agent.name"), "Test");
        assert_eq!(ran.get("Agent.text"), "Agent response");
    }

    #[tokio::test]
    async fn test_agent_executor_parses_json_response() {
        let fields = json!({"output": {"responseObject": "Local.Parsed"}});
        let says = "{\"status\": \"ok\", \"count\": 42}";
        let (ran, _) = call(json!({}), json!({}), fields, says).await;
        assert_eq!(
            ran.get("Local.Parsed"),
            &json!({"status": "ok", "count": 42})
        );
    }
}
