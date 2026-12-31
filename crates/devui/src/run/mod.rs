//! Runs an agent or a workflow for a request.

mod active;
mod agent;
mod job;
mod order;
mod workflow;

use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_hosting::Work;
use serde_json::Value;

pub use active::{Active, Cancelled, Replay};
pub use order::RunOrder;

use self::job::Job;
use crate::conversation::Conversations;
use crate::entity::{EntityInfo, Registry};
use crate::input::Approvals;
use crate::map::short_id;
use crate::refusal::{Answer, Refusal};

/// Everything that a run needs, shared by all requests.
#[derive(Debug, Default)]
pub struct Runner {
    /// The agents and workflows.
    pub registry: Registry,
    /// The conversations.
    pub conversations: Conversations,
    /// The open questions of agents.
    pub approvals: Approvals,
    /// The responses that run now, and the newest ones that ended.
    pub active: Active,
    /// The reader sees the texts of errors.
    pub shows_errors: bool,
}

/// A run that began.
#[derive(Debug)]
#[non_exhaustive]
pub struct Running {
    /// The id of the response.
    pub response_id: String,
    /// The events. The last one has the whole response. When nobody reads them any more, the run stops.
    pub events: Work<Value>,
}

impl Runner {
    /// The entity of a request.
    ///
    /// # Errors
    ///
    /// The request names none, or an unknown one.
    pub fn entity(&self, order: &RunOrder) -> Answer<EntityInfo> {
        let status = http::StatusCode::BAD_REQUEST;
        let id = order.entity_id.as_deref().ok_or_else(|| {
            let text = "Missing entity_id in metadata. Provide metadata.entity_id in request.";
            Refusal::invalid(status, text)
        })?;
        let info = self.registry.find(id);
        info.ok_or_else(|| {
            let text = format!("Entity not found: {id}");
            Refusal::invalid(http::StatusCode::NOT_FOUND, &text)
        })
    }

    /// Starts a run in a task of its own.
    ///
    /// # Errors
    ///
    /// The request names no entity, or an unknown one. All later errors are events of the run.
    pub fn start(self: &Arc<Self>, order: RunOrder) -> Answer<Running> {
        let entity_id = self.entity(&order)?.id;
        let response_id = short_id("resp_", 32);
        let stop = StopToken::new();
        let place = self.active.begin(&response_id, stop.clone());
        let runner = Arc::clone(self);
        let id = response_id.clone();
        let events = Work::start(stop.clone(), move |out| {
            Job::run(runner, order, entity_id, id, stop, out, place)
        });
        Ok(Running {
            response_id,
            events,
        })
    }

    /// Deletes a conversation with its open questions.
    ///
    /// # Errors
    ///
    /// There is none with this id.
    pub fn delete_conversation(&self, id: &str) -> Answer<Value> {
        let answer = self.conversations.delete(id)?;
        self.approvals.forget(id);
        Ok(answer)
    }
}
