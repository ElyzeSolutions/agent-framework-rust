//! The context of one run.

use agent_framework_types::{AgentResponse, Result};

use super::{Halt, Stage};
use crate::{AgentInfo, AgentStream, RunRequest, Tool, Values};

/// One run, as agent middleware sees it.
#[non_exhaustive]
pub struct AgentContext {
    /// Who runs.
    pub agent: AgentInfo,
    /// The tools that the agent has in each run, as [`Agent::tools`](crate::Agent::tools) gives them, for a middleware that writes
    /// down what a run can do. A change here does nothing. The tools of this run alone are in the options of the request.
    pub tools: Vec<Tool>,
    /// What the run gets. A change before `next.run(..)` goes to the run.
    pub request: RunRequest,
    /// The reply. It is empty before `next.run(..)`. Set it without `next` to answer without the model.
    pub reply: Option<AgentStream>,
    /// Data that the agent middleware of this run share.
    pub metadata: Values,
}

impl Stage for AgentContext {
    type Halt = Halt;
}

impl AgentContext {
    /// Starts the context of a run.
    #[must_use]
    pub fn new(agent: AgentInfo, request: RunRequest) -> Self {
        Self {
            agent,
            tools: Vec::new(),
            request,
            reply: None,
            metadata: Values::new(),
        }
    }

    /// Says which tools the agent has.
    #[must_use]
    pub fn with_tools(mut self, tools: Vec<Tool>) -> Self {
        self.tools = tools;
        self
    }

    /// Reads the whole reply, for a middleware that needs the complete answer before it goes on. A reader of the stream waits so
    /// long. There is no answer when nobody made a reply yet.
    ///
    /// # Errors
    ///
    /// The run failed.
    pub async fn response(&mut self) -> Result<Option<AgentResponse>> {
        let Some(reply) = self.reply.take() else {
            return Ok(None);
        };
        let response = match reply.finish().await {
            Ok(response) => response,
            Err(error) => {
                // The error stays the reply. A middleware that forgets it does not hide it from the reader.
                self.reply = Some(AgentStream::from_error(error.clone()));
                return Err(error);
            }
        };
        // The answer is whole, but a reader of a stream must still get its text.
        self.reply = Some(AgentStream::from_response_with(
            response.clone(),
            AgentResponse::to_updates,
        ));
        Ok(Some(response))
    }

    /// Changes the reply on its way out, for example with [`watch`](AgentStream::watch). Live text stays live.
    pub fn change_reply(&mut self, change: impl FnOnce(AgentStream) -> AgentStream) {
        self.reply = self.reply.take().map(change);
    }
}
