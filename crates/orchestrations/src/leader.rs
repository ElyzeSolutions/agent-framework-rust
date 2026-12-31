//! Who leads a team. It is no participant.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, ResponseFormat, RunRequest, Session};
use agent_framework_workflows::{Context, DataTypes};

/// Makes a manager.
pub(crate) type MakeManager<M> = Arc<dyn Fn() -> Arc<M> + Send + Sync>;

/// The manager of a team. A new conversation gets a new one.
pub(crate) struct Leader<M: ?Sized> {
    make: MakeManager<M>,
    now: Mutex<Arc<M>>,
}

impl<M: ?Sized> Leader<M> {
    pub(crate) fn new(make: &MakeManager<M>) -> Self {
        Self {
            now: Mutex::new(make()),
            make: Arc::clone(make),
        }
    }

    pub(crate) fn get(&self) -> Arc<M> {
        Arc::clone(&self.now.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn renew(&self) {
        let new = (self.make)();
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = new;
    }
}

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
