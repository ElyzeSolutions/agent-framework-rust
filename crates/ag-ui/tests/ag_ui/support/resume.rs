//! `approval_resume_helpers`: a run that answers questions which the server already has.

use agent_framework_ag_ui::{AgUiAgent, ApprovalOwner, ApprovalStatus, NewApproval, RequestFacts};
use agent_framework_core::types::Content;
use agent_framework_core::{Tool, ToolError};
use serde_json::{Value, json};

use super::approvals::at;
use super::run::{play_as, user};

const THREAD: &str = "thread-approved-resume";

/// A call that waits for a person.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub call_id: &'a str,
    pub tool: &'a str,
    /// JSON
    pub arguments: &'a str,
    pub owner: ApprovalOwner,
}

impl<'a> Asked<'a> {
    pub const fn new(call_id: &'a str, tool: &'a str) -> Self {
        Self {
            call_id,
            tool,
            arguments: "{}",
            owner: ApprovalOwner::Local,
        }
    }

    pub const fn with(mut self, arguments: &'a str) -> Self {
        self.arguments = arguments;
        self
    }

    fn call(&self) -> Value {
        let function = json!({"name": self.tool, "arguments": self.arguments});
        json!({"id": self.call_id, "type": "function", "function": function})
    }
}

/// Puts the questions into the store, and gives the request that answers them.
pub fn resume_input(agent: &AgUiAgent, asked: &[(Asked<'_>, bool)]) -> Value {
    for (call, _) in asked {
        let question = NewApproval::new(
            call.owner,
            at(THREAD),
            call.call_id,
            call.call_id,
            call.tool,
            call.arguments,
        );
        agent.approvals().ask(question).expect("a question");
    }
    let calls: Value = asked.iter().map(|(call, _)| call.call()).collect();
    let answer = |(call, is_yes): &(Asked<'_>, bool)| json!({"interruptId": call.call_id, "status": "resolved", "payload": {"approved": is_yes}});
    let mut messages = user("Continue")["messages"].clone();
    super::values::push(
        &mut messages,
        json!({"role": "assistant", "content": "", "tool_calls": calls}),
    );
    json!({
        "thread_id": THREAD,
        "run_id": "resume-run",
        "messages": messages,
        "resume": asked.iter().map(answer).collect::<Value>(),
    })
}

/// `approved_resume`: a yes to each question.
pub async fn approve(agent: &AgUiAgent, asked: &[Asked<'_>]) -> Value {
    decide_all(
        agent,
        &asked.iter().map(|call| (*call, true)).collect::<Vec<_>>(),
        RequestFacts::new(),
    )
    .await
}

pub async fn decide_all(
    agent: &AgUiAgent,
    asked: &[(Asked<'_>, bool)],
    context: RequestFacts,
) -> Value {
    play_as(agent, &resume_input(agent, asked), context).await
}

/// `approval_status`
pub fn status_of(agent: &AgUiAgent, call_id: &str) -> ApprovalStatus {
    let found = agent.approvals().find(&at(THREAD), call_id);
    found.expect("an approval").status
}

/// A tool that asks the person for more before it works.
pub fn asking_tool(name: &str, prompts: &Value) -> Tool {
    let prompts = Content::list_from_json(prompts.clone()).expect("contents");
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(
        name,
        "Request input",
        schema,
        move |_: agent_framework_core::types::JsonMap, _| {
            std::future::ready(Err::<String, _>(ToolError::NeedsInput(prompts.clone())))
        },
    )
}

pub fn consent(link: &str) -> Value {
    json!({"type": "oauth_consent_request", "consent_link": link, "user_input_request": true})
}

/// A text that asks the person for more.
pub fn more_input() -> Value {
    json!({"type": "text", "text": "Please provide more input.", "user_input_request": true})
}
