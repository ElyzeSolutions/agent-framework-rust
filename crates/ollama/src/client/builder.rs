use std::sync::Arc;

use agent_framework_core::ClientInfo;
use agent_framework_core::types::Result;

use super::{Inner, OllamaChatClient};
use crate::connection::{ConnectionOptions, PROVIDER, connection_methods};

/// Makes an [`OllamaChatClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct OllamaChatClientBuilder {
    connection: ConnectionOptions,
    model: Option<String>,
}

impl OllamaChatClientBuilder {
    connection_methods!();

    /// The model for a request that names none. Without it `OLLAMA_MODEL` counts.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into()).filter(|model| !model.is_empty());
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// There is no model, or the host has an unknown form.
    pub fn build(self) -> Result<OllamaChatClient> {
        let settings = self.connection.settings()?;
        let model = self.model.or_else(|| settings.text("model"));
        let model = settings.required("model", model)?;
        let connection = self.connection.open(&settings)?;
        let info = ClientInfo {
            provider: PROVIDER.into(),
            model: Some(model.clone()),
            server_address: connection.transport.server_address().map(str::to_owned),
            ..ClientInfo::default()
        };
        Ok(OllamaChatClient(Arc::new(Inner {
            connection,
            info,
            model,
        })))
    }
}
