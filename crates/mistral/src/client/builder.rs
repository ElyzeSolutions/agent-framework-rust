use std::sync::Arc;

use agent_framework_core::ClientInfo;
use agent_framework_core::types::Result;

use super::{Inner, MistralChatClient};
use crate::connection::{ConnectionOptions, PROVIDER, connection_methods};

/// Makes an [`MistralChatClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct MistralChatClientBuilder {
    connection: ConnectionOptions,
    model: Option<String>,
}

impl MistralChatClientBuilder {
    connection_methods!();

    /// The model for a request that names none. Without it `MISTRAL_CHAT_MODEL` counts.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into()).filter(|model| !model.is_empty());
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// There is no key, or the address has a wrong form.
    pub fn build(self) -> Result<MistralChatClient> {
        let settings = self.connection.settings()?;
        let model = self.model.or_else(|| settings.text("chat_model"));
        let connection = self.connection.open(&settings)?;
        let info = ClientInfo {
            provider: PROVIDER.into(),
            model: model.clone(),
            server_address: connection.transport.server_address().map(str::to_owned),
            ..ClientInfo::default()
        };
        Ok(MistralChatClient(Arc::new(Inner {
            connection,
            info,
            model,
        })))
    }
}
