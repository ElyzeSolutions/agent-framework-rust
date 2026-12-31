//! An agent that leads a team. It is no participant.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, ResponseFormat, RunRequest, Session};
use agent_framework_workflows::{Context, DataTypes};

/// Runs the agent with the values that the caller gave for the orchestrator.
pub(crate) async fn ask_leader<S: DataTypes, Y: DataTypes>(
    agent: &Arc<dyn Agent>,
    input: Vec<Message>,
    session: Session,
    format: Option<ResponseFormat>,
    ctx: &Context<S, Y>,
) -> Result<AgentResponse> {
    let mut request = RunRequest::new(input);
    request.session = Some(session);
    request.options.response_format = format;
    request.values = ctx.values()?;
    let answer = agent.respond(request).finish().await?;
    if answer.user_input_requests().next().is_some() {
        let text =
            "The agent that leads the team asks a person or the host. Only participants can do it.";
        return Err(Error::new(ErrorKind::Agent, text));
    }
    Ok(answer)
}
