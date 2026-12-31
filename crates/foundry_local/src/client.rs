//! The client.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};
use agent_framework_openai::completions::{CompletionBody, OpenAiChatCompletionClient};

use crate::{FoundryLocalClientBuilder, LocalModel, LocalService};

/// A chat client for a model on this computer.
///
/// A clone is the same client. When the last client goes away, its connection closes. The service and the model stay as long as the
/// program or another client uses the [`LocalService`].
#[derive(Clone)]
pub struct FoundryLocalClient {
    pub(crate) inner: OpenAiChatCompletionClient,
    pub(crate) service: Arc<dyn LocalService>,
    pub(crate) model: Arc<dyn LocalModel>,
}

impl FoundryLocalClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> FoundryLocalClientBuilder {
        FoundryLocalClientBuilder::default()
    }

    /// The complete id of the model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        self.model.id()
    }

    /// The model itself, for example to load it before the first request.
    #[must_use]
    pub fn local_model(&self) -> &Arc<dyn LocalModel> {
        &self.model
    }

    /// The service that all clients of this process share.
    #[must_use]
    pub fn local_service(&self) -> &Arc<dyn LocalService> {
        &self.service
    }

    /// The address of the API with a slash at the end.
    #[must_use]
    pub fn service_url(&self) -> &str {
        self.inner.service_url()
    }

    /// Writes the body of a request and sends nothing.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<CompletionBody> {
        self.inner.prepare(request)
    }
}

impl ChatClient for FoundryLocalClient {
    fn info(&self) -> &ClientInfo {
        self.inner.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.inner.respond(request)
    }
}

impl fmt::Debug for FoundryLocalClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryLocalClient")
            .field("model", &self.model())
            .field("service_url", &self.service_url())
            .finish_non_exhaustive()
    }
}
