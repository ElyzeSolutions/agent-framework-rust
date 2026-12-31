use std::sync::Arc;

use agent_framework_core::types::Result;

use super::{DEFAULT_MODEL, GeminiEmbeddingClient, Inner, check_model};
use crate::connection::{ConnectionOptions, connection_methods};

/// Makes a [`GeminiEmbeddingClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct GeminiEmbeddingClientBuilder {
    connection: ConnectionOptions,
    model: Option<String>,
}

impl GeminiEmbeddingClientBuilder {
    connection_methods!();

    /// The model: `gemini-embedding-2` or `gemini-embedding-2-preview`. Without it `GOOGLE_EMBEDDING_MODEL` counts, and then
    /// [`DEFAULT_MODEL`].
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, two settings exclude each other, or the client does not know the model.
    pub fn build(self) -> Result<GeminiEmbeddingClient> {
        let settings = self.connection.settings()?;
        let model = self.model.or_else(|| settings.text("embedding_model"));
        let model = model.unwrap_or_else(|| DEFAULT_MODEL.to_owned());
        check_model(&model)?;
        let connection = self.connection.open(&settings)?;
        Ok(GeminiEmbeddingClient(Arc::new(Inner { connection, model })))
    }
}
