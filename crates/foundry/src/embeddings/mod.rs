//! Embeddings with a model in Foundry: texts become vectors.

mod address;
mod builder;
mod dialect;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::types::{Content, Error, Result, ShownUri};
use agent_framework_openai::embeddings::OpenAiEmbeddingClient;
use serde::{Deserialize, Serialize};

pub use builder::FoundryEmbeddingClientBuilder;

use crate::project::wrong;

/// The scope of a token for a Foundry Models endpoint. A project has the scope [`FOUNDRY_SCOPE`](crate::project::FOUNDRY_SCOPE).
pub const MODELS_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// A client of an embedding model in Foundry, through a project or through a Foundry Models endpoint.
///
/// The service has the Embeddings API of `OpenAI`, so [`OpenAiEmbeddingClient`] sends the requests. A clone is the same client.
///
/// Options of Foundry go into [`EmbeddingOptions::with`], beside the ones of [`OpenAiEmbeddingClient`]:
///
/// - `input_type`: what the texts are for the model, for example `query` or `document`.
/// - `extra_parameters`: a map with other fields of the request, for a model that has more options.
///
/// ```no_run
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry::{FoundryEmbeddingClient, FoundryProject};
///
/// # async fn show(project: FoundryProject) -> Result<()> {
/// let client = FoundryEmbeddingClient::builder().project(project).model("text-embedding-3-small").build()?;
/// let vector = client.embed_vector("When does the shop open?", &EmbeddingOptions::new()).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct FoundryEmbeddingClient(Arc<Inner>);

struct Inner {
    client: OpenAiEmbeddingClient,
    settings: FoundryEmbeddingSettings,
    /// `None`: only the transport of the program knows it.
    url: Option<String>,
}

/// What a program can save about a client, to make the same one later. The key, the credential and the headers are not in it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FoundryEmbeddingSettings {
    /// The model for a request that names none.
    pub model: String,
    /// The name of the provider in traces.
    pub provider: String,
    /// The address of the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_endpoint: Option<String>,
    /// The Foundry Models endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// An address can have a query, and this can be a secret.
impl fmt::Debug for FoundryEmbeddingSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryEmbeddingSettings")
            .field("model", &self.model)
            .field("provider", &self.provider)
            .field(
                "project_endpoint",
                &self.project_endpoint.as_deref().map(ShownUri),
            )
            .field("endpoint", &self.endpoint.as_deref().map(ShownUri))
            .finish()
    }
}

impl FoundryEmbeddingClient {
    /// Starts to make a client.
    pub fn builder() -> FoundryEmbeddingClientBuilder {
        FoundryEmbeddingClientBuilder::default()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.settings.model
    }

    /// The address of the Embeddings API with a slash at the end. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> &str {
        self.0.url.as_deref().unwrap_or("Unknown")
    }

    /// What this client is, to save it. [`FoundryEmbeddingClientBuilder::settings`] takes it again.
    #[must_use]
    pub fn settings(&self) -> &FoundryEmbeddingSettings {
        &self.0.settings
    }
}

impl EmbeddingClient for FoundryEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(async move {
            // The errors here say more than the ones of the client below.
            for (index, input) in inputs.iter().enumerate() {
                if input.as_text().is_none() {
                    return Err(no_text(index, input));
                }
            }
            self.0.client.embed(inputs, options).await
        })
    }

    fn info(&self) -> EmbeddingClientInfo {
        let settings = &self.0.settings;
        let mut info = EmbeddingClientInfo::new(&settings.provider).default_model(&settings.model);
        info.url.clone_from(&self.0.url);
        info
    }
}

fn no_text(index: usize, input: &Content) -> Error {
    let media = input
        .as_media()
        .and_then(|media| media.media_type.as_deref());
    if media.is_some_and(|media| media.starts_with("image/")) {
        return wrong(format!(
            "Image Content at index {index} is not supported by FoundryEmbeddingClient. Use CohereEmbeddingClient::foundry of the \
             crate agent-framework-rust-cohere for the models of Cohere in Foundry that take images."
        ));
    }
    let kind = input.type_name();
    let media = media.map_or_else(String::new, |media| format!(" with media_type '{media}'"));
    wrong(format!(
        "Unsupported Content type '{kind}'{media} at index {index}. Expected text content."
    ))
}

impl fmt::Debug for FoundryEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FoundryEmbeddingClient")
            .field(&self.0.settings)
            .finish()
    }
}
