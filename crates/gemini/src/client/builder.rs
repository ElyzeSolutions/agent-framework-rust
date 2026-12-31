use std::sync::Arc;

use agent_framework_core::ClientInfo;
use agent_framework_core::types::{Error, ErrorKind, Result};

use super::{GeminiChatClient, Inner};
use crate::connection::{ConnectionOptions, PROVIDER, connection_methods, named};
use crate::signatures::{Signatures, USUAL_LIMIT};

/// Makes a [`GeminiChatClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct GeminiChatClientBuilder {
    connection: ConnectionOptions,
    model: Option<String>,
    signatures: Option<usize>,
}

impl GeminiChatClientBuilder {
    connection_methods!();

    /// The model for a request that names none. Without it `GOOGLE_MODEL` counts.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// How many thought signatures of function calls the client remembers. The default is 256.
    ///
    /// Gemini wants the signature of a call back. The client needs its own copy only when something between the client and the next
    /// request drops the reasoning of the message.
    #[must_use]
    pub fn max_tracked_thought_signatures(mut self, limit: usize) -> Self {
        self.signatures = Some(limit);
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<GeminiChatClient> {
        let limit = self.signatures.unwrap_or(USUAL_LIMIT);
        if limit == 0 {
            let text = "max_tracked_thought_signatures must be greater than 0.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let settings = self.connection.settings()?;
        let model = named(&settings, "model", self.model);
        let connection = self.connection.open(&settings)?;
        let info = ClientInfo {
            provider: PROVIDER.into(),
            model,
            server_address: connection.transport.server_address().map(str::to_owned),
            ..ClientInfo::default()
        };
        Ok(GeminiChatClient(Arc::new(Inner {
            connection,
            info,
            signatures: Signatures::new(limit),
        })))
    }
}
