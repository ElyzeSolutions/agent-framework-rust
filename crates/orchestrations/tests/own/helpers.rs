//! Agents for the tests of this folder.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_testkit::{AgentReply, ScriptedAgent, in_time};

/// An agent that asks a person before it sends a mail.
pub fn careful(name: &str) -> Arc<ScriptedAgent> {
    ScriptedAgent::new(name, |_, request| {
        let is_answer = |part: &Content| part.as_approval_response().is_some();
        let mut parts = request.input.iter().flat_map(|one| &one.contents);
        if parts.any(is_answer) {
            return AgentReply::from("mail is sent");
        }
        let call = Content::function_call("call-1", "send_mail", "{}");
        vec![Content::approval_request("ask-1", call)].into()
    })
}

/// An agent that uses a tool, and then says one sentence.
pub fn works(name: &str) -> Arc<ScriptedAgent> {
    ScriptedAgent::new(name, |_, _| {
        let call = Content::function_call("call-1", "read_salary", r#"{"who": "Ada"}"#);
        let result = Content::function_result("call-1", "12345");
        AgentResponse::new(vec![
            Message::new(Role::ASSISTANT, vec![call]),
            Message::tool(vec![result]),
            Message::assistant("I looked it up."),
        ])
    })
}

/// Waits until all agents run.
pub async fn all_run(agents: &[&Arc<ScriptedAgent>]) {
    let wait = async {
        while agents.iter().any(|agent| agent.open_runs() == 0) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    in_time(wait).await;
}
