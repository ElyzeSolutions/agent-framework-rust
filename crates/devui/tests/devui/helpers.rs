//! Agents and workflows of the tests, as the file `conftest.py` has them.

use std::path::Path;
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Role};
use agent_framework_declarative::AgentFactory;
use agent_framework_devui::{DefinitionLoader, DevUi, Entity, Factories};
use agent_framework_testkit::{ActingAgent, FakeClient, say};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorResponse, DataValue, ErrorDetails, Workflow, WorkflowBuilder,
    WorkflowData, WorkflowEvent,
};
use serde_json::{Value, json};

use crate::site::{Reply, Site};

/// An agent that says one text.
pub fn mock_agent(id: &str, name: &str, text: &str) -> Entity {
    let agent = ActingAgent::streaming(&[text]).with_info(|info| {
        info.id = id.into();
        info.name = Some(name.into());
    });
    Entity::agent(agent).id(id)
}

/// A server with one agent that says `hi`.
pub fn mock_site() -> Site {
    Site::new(DevUi::new().entity(mock_agent("mock", "Mock", "hi")))
}

/// The fields of an object.
pub fn fields(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

/// The body of an error with this status.
pub fn error_of(reply: &Reply, status: u16) -> Value {
    assert_eq!(reply.status, status, "{}", reply.text);
    serde_json::from_str(&reply.text).unwrap()
}

/// A real agent with a fake model.
pub fn chat_agent(client: &FakeClient, id: &str, name: &str) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).id(id).name(name);
    agent
        .description(format!("The agent {name}"))
        .instructions("You are a helpful test assistant.")
        .build()
        .unwrap()
}

/// Two agents, one after the other.
pub fn sequential_workflow() -> (Workflow, FakeClient) {
    let client = FakeClient::new([
        say("Here's the draft content about the topic."),
        say("Review: Content is clear and well-structured."),
    ]);
    let writer = AgentExecutor::new(Arc::new(chat_agent(&client, "writer", "Writer")));
    let reviewer = AgentExecutor::new(Arc::new(chat_agent(&client, "reviewer", "Reviewer")));
    let (writer, reviewer) = (writer.build().unwrap(), reviewer.build().unwrap());
    let workflow = WorkflowBuilder::new(&writer).name("sequential");
    let workflow = workflow.edge(&writer, &reviewer).build().unwrap();
    (workflow, client)
}

/// The answer of an executor with an agent, as the event of its end has it.
pub fn executor_response(id: &str, text: &str) -> AgentExecutorResponse {
    let response = AgentResponse::new(vec![Message::assistant(text)]);
    let whole = vec![Message::user("User input"), Message::assistant(text)];
    AgentExecutorResponse {
        executor_id: id.to_owned(),
        agent_response: response,
        full_conversation: whole,
    }
}

pub fn invoked(id: &str) -> WorkflowEvent {
    WorkflowEvent::ExecutorInvoked {
        executor_id: id.into(),
        data: DataValue::new("in".to_owned()),
    }
}

pub fn completed(id: &str, data: Vec<DataValue>) -> WorkflowEvent {
    WorkflowEvent::ExecutorCompleted {
        executor_id: id.into(),
        data,
    }
}

pub fn failed(id: &str, message: &str) -> WorkflowEvent {
    WorkflowEvent::ExecutorFailed {
        executor_id: id.into(),
        details: ErrorDetails {
            error_type: "TestError".to_owned(),
            message: message.to_owned(),
            traceback: None,
            executor_id: None,
            extra: None,
        },
    }
}

pub fn output(id: &str, data: impl WorkflowData) -> WorkflowEvent {
    WorkflowEvent::Output {
        executor_id: id.into(),
        data: data.into_value(),
    }
}

/// A message of a person in the form of the Responses API.
pub fn user_message(content: &Value) -> Value {
    json!([{ "type": "message", "role": "user", "content": content }])
}

/// An answer of a tool.
pub fn tool_message(content: Content) -> Message {
    Message::new(Role::TOOL, vec![content])
}

/// Loads definitions with a fake model.
pub fn loader(client: &FakeClient) -> DefinitionLoader {
    let client = client.clone();
    DefinitionLoader::new(move |_| {
        let agents = AgentFactory::new().client(client.clone());
        Ok(Factories {
            agents,
            ..Factories::default()
        })
    })
}

/// The definition of an agent.
pub const WEATHER_AGENT: &str = "kind: Prompt\nname: Weather Agent\ndescription: Gets weather information\n\
                                 instructions: Say how the weather is.\n";

/// The definition of a workflow that says one text.
pub const GREETING_WORKFLOW: &str = "kind: Workflow\ntrigger:\n  kind: OnConversationStart\n  id: greeting\n  actions:\n    \
                                     - kind: SendActivity\n      id: say_hello\n      activity: Hello\n";

/// A folder with an agent and a workflow, each in a folder of its own.
pub fn entities() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "weather_agent/agent.yaml", WEATHER_AGENT);
    write(folder.path(), "greeting/workflow.yaml", GREETING_WORKFLOW);
    folder
}

pub fn write(folder: &Path, name: &str, text: &str) {
    let file = folder.join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}
