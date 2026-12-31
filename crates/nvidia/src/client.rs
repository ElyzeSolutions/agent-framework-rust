//! The client.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::types::{Content, Result, UsageDetails};
use agent_framework_openai::embeddings::OpenAiEmbeddingClient;

use crate::batches::batches;
use crate::builder::{Builder, NvidiaSettings};

/// A client of the embedding models of NVIDIA NIM.
///
/// The service has the Embeddings API of `OpenAI`, so [`OpenAiEmbeddingClient`] sends the requests. A clone is the same client. A long
/// list goes out in several requests, one after the other. When one of them fails, the whole call fails.
///
/// Options of NVIDIA go into [`EmbeddingOptions::with`], beside the ones of [`OpenAiEmbeddingClient`]:
///
/// - `input_type`: `passage` for texts that you save, `query` for a question. Many models make other vectors for the two.
/// - `truncate`: `START` or `END` cut a text that is too long at this side, `NONE` refuses it. Without it the service shortens a text
///   itself, but it refuses one above 65,536 letters.
///
/// ```no_run
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
/// use agent_framework_nvidia::NvidiaEmbeddingClient;
///
/// # async fn example() -> Result<(), agent_framework_core::types::Error> {
/// // The key comes from NVIDIA_API_KEY.
/// let client = NvidiaEmbeddingClient::builder().model("nvidia/nemotron-3-embed-1b").build()?;
/// let question = EmbeddingOptions::new().with("input_type", "query");
/// let vector = client.embed_one("What does NIM serve?", &question).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct NvidiaEmbeddingClient(Arc<Inner>);

struct Inner {
    client: OpenAiEmbeddingClient,
    settings: NvidiaSettings,
}

impl NvidiaEmbeddingClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> Builder {
        Builder::default()
    }

    pub(crate) fn from_parts(client: OpenAiEmbeddingClient, settings: NvidiaSettings) -> Self {
        Self(Arc::new(Inner { client, settings }))
    }

    /// The model for a request that names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.settings.model
    }

    /// The address of the service.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.settings.base_url
    }

    /// The model and the address, to save them. [`Builder::settings`] takes them again.
    #[must_use]
    pub fn settings(&self) -> &NvidiaSettings {
        &self.0.settings
    }

    async fn all(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        let batches = batches(inputs)?;
        if let [] | [_] = batches.as_slice() {
            return self.0.client.embed(inputs, options).await;
        }
        let mut out = Embeddings::default().with_options(options.clone());
        let mut usage: Option<UsageDetails> = None;
        for batch in batches {
            let answer = self.0.client.embed(batch, options).await?;
            if let Some(more) = &answer.usage {
                *usage.get_or_insert_default() += more;
            }
            out.extend(answer);
        }
        out.usage = usage;
        Ok(out)
    }
}

impl EmbeddingClient for NvidiaEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.all(inputs, options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.0.client.info().url(self.service_url())
    }
}

impl fmt::Debug for NvidiaEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("NvidiaEmbeddingClient")
            .field(&self.0.settings)
            .finish()
    }
}
