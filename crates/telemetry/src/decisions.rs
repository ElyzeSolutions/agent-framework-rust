//! Tells about the questions of a program to a decision client.

use std::sync::Arc;

use agent_framework_core::decision::{
    DecisionClient, DecisionClientInfo, DecisionOptions, DecisionRequest, DecisionResponse,
};
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, share};
use serde_json::json;

use crate::logged::Watch;

/// A decision client that writes a log line when a request starts and when it ends.
///
/// The lines are as the ones of [`LoggedClient`](crate::LoggedClient): only with the switch for private data and with the level trace
/// do they have the questions, the state and the answers.
#[derive(Clone)]
pub struct LoggedDecisionClient {
    next: Arc<dyn DecisionClient>,
    telemetry: Option<Telemetry>,
}

impl LoggedDecisionClient {
    /// Writes about this client, with the switches of the process.
    pub fn new(next: impl DecisionClient + 'static) -> Self {
        let next: Arc<dyn DecisionClient> = share(next, |it| it);
        Self {
            next,
            telemetry: None,
        }
    }

    /// Uses these switches and not the ones of the process.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }
}

impl DecisionClient for LoggedDecisionClient {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(async move {
            let telemetry = self.telemetry.as_ref();
            let telemetry = telemetry.unwrap_or_else(|| Telemetry::process());
            // The options of one provider can have a header with a credential, so they are in no line.
            let asked = || json!({"modelId": options.model, "request": request}).to_string();
            let mut watch = Watch::start("Request for a decision", telemetry, asked);
            let answer = self.next.decide(request, options).await;
            match &answer {
                Ok(response) => watch.answered(|| json!(response).to_string()),
                Err(error) => watch.failed(error),
            }
            answer
        })
    }

    fn info(&self) -> DecisionClientInfo {
        self.next.info()
    }
}
