//! The agents and tools that a workflow can name.

use agent_framework_agent::ChatAgent;
use agent_framework_core::Tool;
use agent_framework_declarative::{AgentFactory, WorkflowFactory};
use agent_framework_testkit::{FakeClient, in_time, say, tool};
use serde_json::{Value, json};
use tempfile::tempdir;

use crate::support::flow::{Flow, refused_yaml};

/// The outputs of a workflow that calls one agent.
async fn call(factory: WorkflowFactory, agents: Value, name: &str) -> Vec<String> {
    let action = json!({"kind": "InvokeAzureAgent", "agent": name});
    let definition = json!({"agents": agents, "actions": [action]});
    let flow = Flow::with(factory, definition);
    flow.run("Hello".to_owned()).await.outputs()
}

/// An agent that always gives this text.
fn agent(text: &str) -> ChatAgent {
    ChatAgent::builder(FakeClient::new([say(text)]))
        .build()
        .unwrap()
}

fn double() -> Tool {
    tool("double", &["x"], |arguments| {
        (arguments["x"].as_i64().unwrap() * 2).to_string()
    })
}

mod test_workflow_factory_agent_registration {
    use super::*;

    #[tokio::test]
    async fn test_register_agent() {
        let factory = WorkflowFactory::new().agent("myAgent", agent("Hi"));
        assert_eq!(factory.agent_names().collect::<Vec<_>>(), ["myAgent"]);
        assert_eq!(call(factory, json!({}), "myAgent").await, ["Hi"]);
    }
}

mod test_workflow_factory_tool_registration {
    use super::*;

    #[test]
    fn test_register_tool_basic() {
        let factory = WorkflowFactory::new().tool("my_tool", double());
        assert_eq!(factory.tool_names().collect::<Vec<_>>(), ["my_tool"]);
    }

    #[test]
    fn test_register_multiple_tools() {
        let factory = WorkflowFactory::new()
            .tool("multiply", double())
            .tool("add", double());
        assert_eq!(
            factory.tool_names().collect::<Vec<_>>(),
            ["add", "multiply"]
        );
    }
}

mod test_workflow_factory_chaining {
    use super::*;

    #[test]
    fn test_fluent_agent_registration() {
        let factory = WorkflowFactory::new()
            .agent("agent1", agent("1"))
            .agent("agent2", agent("2"));
        assert_eq!(
            factory.agent_names().collect::<Vec<_>>(),
            ["agent1", "agent2"]
        );
    }

    #[test]
    fn test_fluent_mixed_registration() {
        let factory = WorkflowFactory::new()
            .agent("agent", agent("1"))
            .tool("tool", double());
        assert_eq!(factory.agent_names().collect::<Vec<_>>(), ["agent"]);
        assert_eq!(factory.tool_names().collect::<Vec<_>>(), ["tool"]);
    }
}

mod test_workflow_factory_agent_creation {
    use super::*;

    const ACTION: &str = "actions:\n  - kind: InvokeAzureAgent\n    agent: TestAgent\n";

    fn agents(text: &str) -> AgentFactory {
        AgentFactory::new().client(FakeClient::new([say(text)]))
    }

    #[tokio::test]
    async fn test_agent_loading_warns_and_reuses_factory() {
        // Two workflows of one factory share its client.
        let client = FakeClient::new([say("one"), say("two")]);
        let factory =
            WorkflowFactory::new().agent_factory(AgentFactory::new().client(client.clone()));
        let definition = json!({"TestAgent": {"kind": "Prompt", "name": "TestAgent", "instructions": "Be helpful."}});
        assert_eq!(
            call(factory.clone(), definition.clone(), "TestAgent").await,
            ["one"]
        );
        assert_eq!(call(factory, definition, "TestAgent").await, ["two"]);
        assert_eq!(client.calls(), 2);
    }

    #[tokio::test]
    async fn test_explicit_agent_factory_emits_experimental_warning() {
        let factory = WorkflowFactory::new().agent_factory(agents("Hi"));
        let definition = json!({"TestAgent": {"kind": "Prompt", "name": "TestAgent"}});
        assert_eq!(call(factory, definition, "TestAgent").await, ["Hi"]);
    }

    #[tokio::test]
    async fn test_agent_creation_with_file_reference() {
        let folder = tempdir().unwrap();
        let agent = "kind: Prompt\nname: TestAgent\ndescription: A test agent\ninstructions: You are a test agent.\n";
        std::fs::write(folder.path().join("test_agent.yaml"), agent).unwrap();
        let path = folder.path().join("workflow.yaml");
        let yaml = format!("agents:\n  TestAgent:\n    file: test_agent.yaml\n{ACTION}");
        std::fs::write(&path, yaml).unwrap();
        let factory = WorkflowFactory::new().agent_factory(agents("Hi"));
        let error = in_time(factory.workflow_from_file(&path))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("did not allow the file"),
            "{error}"
        );
        let factory = factory.agent_folder(folder.path());
        let workflow = in_time(factory.workflow_from_file(&path)).await.unwrap();
        let ran = Flow::from(workflow).run("Hello".to_owned()).await;
        assert_eq!(ran.outputs(), ["Hi"]);
    }

    #[test]
    fn test_agent_connection_definition_raises() {
        let error = refused_yaml(&format!(
            "agents:\n  MyAgent:\n    connection: azure\n{ACTION}"
        ));
        assert!(
            error.to_string().contains("Connection-based agents"),
            "{error}"
        );
    }

    #[test]
    fn test_invalid_agent_definition_raises() {
        let error = refused_yaml(&format!(
            "agents:\n  MyAgent:\n    unknown_field: value\n{ACTION}"
        ));
        assert!(
            error.to_string().contains("Invalid agent definition"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn test_preregistered_agent_not_overwritten() {
        let factory = WorkflowFactory::new().agent("TestAgent", agent("Preregistered"));
        let definition = json!({"TestAgent": {"kind": "Agent", "name": "OverrideAttempt"}});
        assert_eq!(
            call(factory, definition, "TestAgent").await,
            ["Preregistered"]
        );
    }
}
