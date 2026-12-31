//! The toolboxes that the host opens for each answer.

use agent_framework_core::types::Content;
use agent_framework_core::{Tool, Values};
use agent_framework_foundry::toolbox::ConsentNeeded;

use super::Host;
use crate::server::Exchange;

impl Host {
    /// What the tools of a run find out about its request.
    pub(super) fn values(&self, exchange: &Exchange) -> Values {
        let values = exchange.values();
        if self.offered.toolboxes().is_empty() {
            return values;
        }
        // Two answers for the same call can work at the same time, and the first one must not end the connection of the other one.
        let request = exchange.hosted_request().run(&*exchange.id);
        values.with(request)
    }

    /// The tools of the toolboxes for this answer, or the consents that the person must give first.
    pub(super) async fn open_toolboxes(
        &self,
        exchange: &Exchange,
    ) -> Result<Vec<Tool>, Vec<Content>> {
        if self.offered.toolboxes().is_empty() {
            return Ok(Vec::new());
        }
        let answer = self.offered.open(&self.values(exchange)).await;
        if answer.consents.is_empty() {
            return Ok(answer.tools);
        }
        let consents = answer.consents.iter();
        Err(consents.flat_map(ConsentNeeded::contents).collect())
    }

    /// Ends the connections of this answer.
    pub(super) async fn close_toolboxes(&self, exchange: &Exchange) {
        if self.offered.toolboxes().is_empty() {
            return;
        }
        if let Err(error) = self.offered.end_request(&self.values(exchange)).await {
            // The answer is ready, so this changes nothing for the caller. The text of the error can have data of the server.
            tracing::warn!(kind = ?error.kind(), "A connection to a toolbox did not end with its answer");
        }
    }
}
