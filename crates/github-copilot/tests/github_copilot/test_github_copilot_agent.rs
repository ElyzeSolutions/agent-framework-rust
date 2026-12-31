//! `test_github_copilot_agent.py`

mod test_git_hub_copilot_agent_context_providers;
mod test_git_hub_copilot_agent_deprecated_function_approval;
mod test_git_hub_copilot_agent_error_handling;
mod test_git_hub_copilot_agent_file_hooks_warning;
mod test_git_hub_copilot_agent_function_approval;
mod test_git_hub_copilot_agent_init;
mod test_git_hub_copilot_agent_lifecycle;
mod test_git_hub_copilot_agent_mcp_servers;
mod test_git_hub_copilot_agent_options_passthrough;
mod test_git_hub_copilot_agent_permissions;
mod test_git_hub_copilot_agent_provider;
mod test_git_hub_copilot_agent_run;
mod test_git_hub_copilot_agent_run_streaming;
mod test_git_hub_copilot_agent_session_management;
mod test_git_hub_copilot_agent_structured_output;
mod test_git_hub_copilot_agent_tool_conversion;
mod test_git_hub_copilot_attachments;
mod test_normalize_approve_for_session;

use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::copilot_sdk::SystemMessageConfig;
use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgent};
use agent_framework_testkit::in_time;
use serde_json::Value;

use crate::common::FakeCopilot;

/// An agent with these options. It starts no program before a run.
fn options_of(options: CopilotOptions) -> GitHubCopilotAgent {
    let builder = FakeCopilot::usual().builder().options(options);
    builder.build().unwrap()
}

fn system_message(mode: &str, text: &str) -> CopilotOptions {
    let message = SystemMessageConfig::new().with_mode(mode);
    CopilotOptions {
        system_message: Some(message.with_content(text)),
        ..CopilotOptions::default()
    }
}

/// What Copilot gets for a new conversation with the options of the agent and of the run.
async fn created(agent: CopilotOptions, run: CopilotOptions) -> Value {
    let fake = FakeCopilot::usual();
    let agent = fake.builder().options(agent).build().unwrap();
    in_time(agent.run("Hi").value(run)).await.unwrap();
    fake.created()
}

/// What Copilot gets for a conversation that goes on.
async fn resumed(agent: CopilotOptions, run: CopilotOptions) -> Value {
    let fake = FakeCopilot::usual();
    let agent = fake.builder().options(agent).build().unwrap();
    in_time(agent.run("Hi").session(&existing()).value(run))
        .await
        .unwrap();
    assert_eq!(fake.sent("session.create").len(), 0);
    let options = fake.resumed();
    assert_eq!(options["sessionId"], "existing-session-id");
    options
}

/// A session whose conversation Copilot has already.
fn existing() -> Session {
    let session = Session::new();
    session.set_service_id(Some("existing-session-id".into()));
    session
}
