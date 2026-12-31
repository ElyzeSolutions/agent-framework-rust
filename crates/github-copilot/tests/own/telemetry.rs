//! The span of a run.

use agent_framework_core::{AgentExt, ChatOptions, Session};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_testkit::{Recorder, in_time, tool};
use serde_json::json;

use crate::common::{FakeCopilot, calls, idle, stream};

#[tokio::test]
async fn a_run_has_a_span_with_its_model_and_conversation() {
    let options = |model: &str| CopilotOptions {
        model: Some(model.to_owned()),
        ..CopilotOptions::default()
    };
    let agent = FakeCopilot::usual().builder().name("helper");
    let agent = agent.options(options("agent-model")).build().unwrap();
    let session = Session::new();
    session.set_service_id(Some("existing".into()));
    let recording = Recorder::start();
    let telemetry = || recording.telemetry(&[]).unwrap();
    let run = agent.run("Hi").value(telemetry()).session(&session);
    in_time(run).await.unwrap();
    let run = agent.run("Hi").value(telemetry());
    in_time(stream(run.value(options("run-model"))))
        .await
        .unwrap();
    let last = ChatOptions {
        model: Some("option-model".to_owned()),
        ..ChatOptions::default()
    };
    let run = agent.run("Hi").value(telemetry());
    in_time(run.value(options("run-model")).options(last))
        .await
        .unwrap();
    // The library for Copilot has spans of its own.
    let mut spans = recording.spans();
    spans.retain(|span| span.name.starts_with("invoke_agent"));
    let models = ["agent-model", "run-model", "option-model"];
    assert_eq!(spans.len(), models.len());
    for (span, model) in spans.iter().zip(models) {
        assert_eq!(span.name, "invoke_agent helper");
        assert!(span.is_closed && !span.is_error());
        let field = |name: &str| span.get(name).unwrap();
        assert_eq!(field("gen_ai.provider.name"), "github.copilot");
        assert_eq!(field("gen_ai.request.model"), model);
        // The words of the conversation have their own switch.
        assert_eq!(span.get("gen_ai.input.messages"), None);
    }
    let conversation = spans[0].get("gen_ai.conversation.id");
    assert_eq!(conversation.as_deref(), Some("existing"));
}

/// The library calls the tools from a task that knows nothing about the run.
#[tokio::test]
async fn a_tool_is_in_the_span_of_its_run() {
    let fake = FakeCopilot::saying([calls("1", "look", &json!({})), idle()]);
    let look = tool("look", &[], |_| "seen".to_owned());
    let agent = fake.builder().tools(look).build().unwrap();
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[]).unwrap();
    in_time(agent.run("Hi").value(telemetry)).await.unwrap();
    let spans = recording.spans();
    let find = |name: &str| spans.iter().find(|span| span.name.starts_with(name));
    let (run, tool) = (find("invoke_agent").unwrap(), find("execute_tool").unwrap());
    assert!(tool.is_in(run));
    assert!(tool.is_closed && run.is_closed);
}
