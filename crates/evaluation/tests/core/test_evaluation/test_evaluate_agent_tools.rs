//! The tools of the items of an evaluation.

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ExposedTools, Tool};
use agent_framework_core::{ResponseStream, RunRequest};
use agent_framework_evaluation::{AgentEvaluation, Check, EvalCase};
use serde_json::json;

/// Runs with one tool, and says so in its answer.
struct Worker(AgentInfo, Tool);

impl Agent for Worker {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        assert!(
            request.options.tools.is_empty(),
            "the tools are only for the evaluation"
        );
        let mut answer = AgentResponse::new(vec![Message::assistant("Done")]);
        let mut exposed = ExposedTools::default();
        exposed.record(std::slice::from_ref(&self.1));
        exposed.write_to(&mut answer.additional_properties);
        ResponseStream::generate(async move |_| Ok(answer))
    }
}

fn tool(name: &str) -> Tool {
    Tool::declaration(name, "", json!({"type": "object", "properties": {}}))
}

fn has_only(tool: &Tool) -> Check {
    let tool = tool.clone();
    Check::new("has_explicit_tools", move |item| {
        item.tools.len() == 1 && item.tools.iter().all(|other| other.is_same(&tool))
    })
}

#[tokio::test]
async fn test_explicit_tools_override_fresh_run() {
    let agent = Worker(AgentInfo::default(), tool("configured"));
    let explicit = tool("explicit");
    let evaluation = AgentEvaluation::new(["Test"]).agent(&agent);
    let evaluation = evaluation.tools(&explicit).check(has_only(&explicit));
    assert_eq!(evaluation.run().await.unwrap()[0].passed(), 1);
}

#[tokio::test]
async fn test_explicit_tools_for_restored_response() {
    let answer = AgentResponse::new(vec![Message::assistant("Done")]);
    let saved = serde_json::to_string(&answer).unwrap();
    let case = EvalCase::new("Test").answered(serde_json::from_str(&saved).unwrap());
    let explicit = tool("load_skill");
    let evaluation = AgentEvaluation::new([case]).tools(&explicit);
    let results = evaluation.check(has_only(&explicit)).run().await.unwrap();
    assert_eq!(results[0].passed(), 1);
}
