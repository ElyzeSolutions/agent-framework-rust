//! The embedding client: texts, images, sound, video and documents become vectors.

mod answer;
mod builder;
mod input;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::types::{Content, Error, ErrorKind, Result, ShownUri};
use agent_framework_transport::TransportRequest;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use serde_json::{Value, json};

pub use builder::GeminiEmbeddingClientBuilder;
pub use input::{TaskType, together};

use crate::connection::{Connection, PROVIDER};
use crate::errors::Words;

/// The model when nobody names one.
pub const DEFAULT_MODEL: &str = "gemini-embedding-2";
const MODELS: [&str; 2] = [DEFAULT_MODEL, "gemini-embedding-2-preview"];

const LONGEST_BODY: usize = 256 * 1024 * 1024;

const EMBEDDINGS: Words = Words {
    failed: (ErrorKind::Integration, "Gemini embeddings request failed"),
    refused_login: (
        ErrorKind::IntegrationInvalidAuth,
        "Gemini embeddings authentication failed",
    ),
    wrong_request: (
        ErrorKind::IntegrationInvalidRequest,
        "Invalid Gemini embeddings request",
    ),
};

/// An embedding client of the Gemini Developer API or of Vertex AI.
///
/// The model `gemini-embedding-2` reads the purpose of a text from the text itself. So each request with a text needs the option
/// `task_type`, see [`TaskType`]. An input that is a file needs none.
///
/// ```no_run
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
/// use agent_framework_gemini::embedding::{GeminiEmbeddingClient, TaskType};
///
/// # async fn run() -> Result<(), agent_framework_core::types::Error> {
/// let client = GeminiEmbeddingClient::builder().build()?;
/// let options = EmbeddingOptions::new().with("task_type", TaskType::RetrievalQuery);
/// let vector = client.embed_vector("When does the shop open?", &options).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct GeminiEmbeddingClient(Arc<Inner>);

struct Inner {
    connection: Connection,
    model: String,
}

impl GeminiEmbeddingClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> GeminiEmbeddingClientBuilder {
        GeminiEmbeddingClientBuilder::default()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The address of the service, without a slash at the end.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.service_url
    }
}

/// Another model needs another form of its texts, so this client refuses it.
fn check_model(model: &str) -> Result<&str> {
    if model.trim().is_empty() {
        return Err(wrong("model must be a non-empty string"));
    }
    if !MODELS.contains(&model) {
        return Err(wrong(&format!(
            "Unsupported Gemini embedding model '{model}'; use gemini-embedding-2 or gemini-embedding-2-preview."
        )));
    }
    Ok(model)
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

impl Inner {
    async fn embed(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        if inputs.is_empty() {
            return Ok(Embeddings::default().with_options(options.clone()));
        }
        let model = check_model(options.model.as_deref().unwrap_or(&self.model))?;
        let contents = input::write(inputs, options)?;
        let mut reader = answer::Reader::new(model, options.dimensions);
        if self.connection.place.is_vertex() {
            // Vertex AI takes one input with each request.
            for content in contents {
                let mut body = json!({"content": content});
                if let (Some(size), Some(fields)) = (options.dimensions, body.as_object_mut()) {
                    let config = json!({"outputDimensionality": size});
                    fields.insert("embedContentConfig".to_owned(), config);
                }
                let answer = self.send(model, "embedContent", &body).await?;
                reader.add_vertex(&answer)?;
            }
        } else {
            let count = contents.len();
            let name = self.connection.place.model(model)?;
            let request = |content| {
                let mut request = json!({"model": name, "content": content});
                if let (Some(size), Some(fields)) = (options.dimensions, request.as_object_mut()) {
                    fields.insert("outputDimensionality".to_owned(), size.into());
                }
                request
            };
            let requests: Vec<_> = contents.into_iter().map(request).collect();
            let body = json!({"requests": requests});
            let answer = self.send(model, "batchEmbedContents", &body).await?;
            reader.add_batch(&answer, count)?;
        }
        Ok(reader.finish().with_options(options.clone()))
    }

    async fn send(&self, model: &str, method: &str, body: &Value) -> Result<Value> {
        let path = self.connection.path(model, method)?;
        let mut request = TransportRequest::new(Method::POST, path, serde_json::to_vec(body)?);
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(CONTENT_TYPE, json.clone());
        request.headers.insert(ACCEPT, json);
        request.call.model = Some(model.into());
        request.call.idle_timeout = self.connection.idle_timeout;
        let answer = self.connection.transport.send(request).await;
        let answer = answer.map_err(|error| EMBEDDINGS.no_answer(error))?;
        if !answer.status.is_success() {
            let refusal = EMBEDDINGS.refusal(answer.status, answer.headers, answer.body);
            return Err(refusal.await);
        }
        let body = answer.body.read(LONGEST_BODY).await;
        let body = body.map_err(|error| EMBEDDINGS.no_answer(error))?;
        let value = serde_json::from_slice(&body)
            .map_err(|error| answer::invalid("an invalid response").with_source(error))?;
        match EMBEDDINGS.inside(&value) {
            Some(error) => Err(error),
            None => Ok(value),
        }
    }
}

impl EmbeddingClient for GeminiEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.0.embed(inputs, options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::new(PROVIDER)
            .url(self.service_url())
            .default_model(self.model())
    }
}

impl fmt::Debug for GeminiEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeminiEmbeddingClient")
            .field("model", &self.0.model)
            .field("service_url", &ShownUri(&self.0.connection.service_url))
            .finish_non_exhaustive()
    }
}
