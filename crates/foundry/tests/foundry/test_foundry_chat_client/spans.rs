use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::names;
use agent_framework_core::{AgentExt as _, Tool};
use agent_framework_foundry::tools::CodeInterpreter;
use agent_framework_testkit::Recorder;
use serde_json::json;

use crate::foundry::client_of;
use crate::requests::{Service, run};

/// The span of a run tells the type and the name of the tool, and not its files.
#[test]
fn test_code_interpreter_tool_serializes_to_otel_tool_definitions() {
    let recording = Recorder::start();
    let tool = CodeInterpreter {
        file_ids: vec!["assistant-abc123".into()],
        ..CodeInterpreter::default()
    };
    let agent = ChatAgent::builder(client_of(&Service::new())).tools(Tool::try_from(tool).unwrap());
    let agent = agent.build().unwrap();
    let telemetry = recording.telemetry(&[]).unwrap();
    run(async { agent.run("hi").value(telemetry).await }).unwrap();
    let spans = recording.spans();
    let mut definitions = spans
        .iter()
        .filter_map(|span| span.json(names::TOOL_DEFINITIONS));
    let expected = json!([{"type": "code_interpreter", "name": "code_interpreter"}]);
    assert_eq!(definitions.next(), Some(expected));
}
