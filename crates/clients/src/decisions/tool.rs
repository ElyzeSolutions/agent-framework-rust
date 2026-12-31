//! A decision as a tool of a model.

use std::sync::Arc;

use agent_framework_core::decision::{DecisionClient, DecisionOptions};
use agent_framework_core::types::Error;
use agent_framework_core::{Json, Tool, share};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::definition::DecisionDefinition;

/// What the model sends.
#[derive(Deserialize, JsonSchema)]
struct Arguments<S> {
    /// The application state for the declared decision.
    state: S,
}

impl<T: DeserializeOwned + Serialize + Send + 'static> DecisionDefinition<T> {
    /// A tool that asks these questions about the state that the model sends. `S` is the type of this state. The model gets only the
    /// value: no probabilities of single candidates, no usage and no other data of the service.
    ///
    /// A question without an answer is a failure of the tool, as each other error of [`decide`](Self::decide).
    pub fn into_tool<S>(
        self,
        name: impl Into<String>,
        description: impl Into<String>,
        client: impl DecisionClient + 'static,
        options: DecisionOptions,
    ) -> Tool
    where
        S: DeserializeOwned + Serialize + JsonSchema + Send + 'static,
    {
        let client: Arc<dyn DecisionClient> = share(client, |it| it);
        let parts = Arc::new((self, client, options));
        Tool::new(name, description, move |arguments: Arguments<S>| {
            let parts = Arc::clone(&parts);
            async move {
                let (definition, client, options) = &*parts;
                let request = definition.request().state(arguments.state)?;
                let decision = definition.decide(client, &request, options).await?;
                Ok::<_, Error>(Json(decision.value))
            }
        })
    }
}
