//! The embedding client: texts become vectors.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    Element, Embedding, EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings, Vector,
};
use agent_framework_core::types::{
    Content, Error, ErrorKind, JsonMap, Result, ShownUri, UsageDetails,
};
use serde_json::Value;

use crate::connection::{Connection, ConnectionOptions, PROVIDER, connection_methods};
use crate::errors::Failure;

const LONGEST_BODY: usize = 256 * 1024 * 1024;
const FAILURE: Failure = Failure(ErrorKind::Integration, "Ollama embeddings request failed");

/// An embedding client of a server of Ollama.
///
/// Two options of Ollama go into the open options: `truncate` (`false` makes a text that is too long an error), and `keep_alive` (how
/// long the model stays in the memory, for example `"5m"` or `300`).
///
/// ```no_run
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
/// use agent_framework_ollama::OllamaEmbeddingClient;
///
/// # async fn run() -> Result<(), agent_framework_core::types::Error> {
/// let client = OllamaEmbeddingClient::builder().model("nomic-embed-text").build()?;
/// let options = EmbeddingOptions::new().with("keep_alive", "10m");
/// let vector = client.embed_vector("When does the shop open?", &options).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OllamaEmbeddingClient(Arc<Inner>);

struct Inner {
    connection: Connection,
    model: String,
}

/// Makes an [`OllamaEmbeddingClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct OllamaEmbeddingClientBuilder {
    connection: ConnectionOptions,
    model: Option<String>,
}

impl OllamaEmbeddingClientBuilder {
    connection_methods!();

    /// The model for a request that names none. Without it `OLLAMA_EMBEDDING_MODEL` counts.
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
    pub fn build(self) -> Result<OllamaEmbeddingClient> {
        let settings = self.connection.settings()?;
        let model = self.model.or_else(|| settings.text("embedding_model"));
        let model = settings.required("embedding_model", model)?;
        let connection = self.connection.open(&settings)?;
        Ok(OllamaEmbeddingClient(Arc::new(Inner { connection, model })))
    }
}

impl OllamaEmbeddingClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> OllamaEmbeddingClientBuilder {
        OllamaEmbeddingClientBuilder::default()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The address of the server, without a slash at the end.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.service_url
    }
}

impl Inner {
    async fn embed(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        if inputs.is_empty() {
            return Ok(Embeddings::default().with_options(options.clone()));
        }
        let own = options.model.as_deref().filter(|model| !model.is_empty());
        let model = own.unwrap_or(&self.model);
        let mut request = self
            .connection
            .request("api/embed", &body(model, inputs, options)?)?;
        request.call.model = Some(model.into());
        let answer = self.connection.send(request, FAILURE).await?;
        let answer = answer.body.read(LONGEST_BODY).await;
        let answer = answer.map_err(|error| FAILURE.no_answer(error))?;
        let answer: Value = serde_json::from_slice(&answer)
            .map_err(|error| invalid("an answer in an unknown form").with_source(error))?;
        if let Some(error) = FAILURE.inside(&answer) {
            return Err(error);
        }
        Ok(read(&answer, inputs.len(), model)?.with_options(options.clone()))
    }
}

fn body(model: &str, inputs: &[Content], options: &EmbeddingOptions) -> Result<JsonMap> {
    let text = |(index, input): (usize, &Content)| {
        let text = input.as_text().map(Value::from);
        text.ok_or_else(|| {
            let name = input.type_name();
            let text =
                format!("Ollama embeds only text, but the input at index {index} is '{name}'.");
            Error::new(ErrorKind::InvalidValue, text)
        })
    };
    let texts = inputs.iter().enumerate().map(text);
    let texts = texts.collect::<Result<Vec<_>>>()?;
    let mut body = JsonMap::new();
    body.insert("model".to_owned(), model.into());
    body.insert("input".to_owned(), texts.into());
    if let Some(size) = options.dimensions.filter(|size| *size > 0) {
        body.insert("dimensions".to_owned(), size.into());
    }
    for name in ["truncate", "keep_alive"] {
        let value = options.additional_properties.get(name);
        if let Some(value) = value.filter(|value| !value.is_null()) {
            body.insert(name.to_owned(), value.clone());
        }
    }
    Ok(body)
}

fn read(answer: &Value, inputs: usize, asked: &str) -> Result<Embeddings> {
    let named = answer.get("model").and_then(Value::as_str);
    let model = named.filter(|name| !name.is_empty()).unwrap_or(asked);
    let found = answer.get("embeddings").and_then(Value::as_array);
    let found = found.map_or_default(Vec::as_slice);
    // With another number nobody knows which vector belongs to which text.
    if found.len() != inputs {
        let count = found.len();
        return Err(invalid(&format!("{count} vectors for {inputs} inputs")));
    }
    let vector = |numbers: &Value| {
        let vector = Vector::from_json(numbers.clone(), &Element::Float32);
        let vector = vector.ok().flatten();
        let vector = vector.filter(|vector| vector.dimensions().is_some_and(|size| size > 0));
        let vector = vector.ok_or_else(|| invalid("an invalid vector"))?;
        Ok(Embedding::new(vector).model(model))
    };
    let items = found.iter().map(vector).collect::<Result<Vec<_>>>()?;
    let all = Embeddings::new(items);
    let tokens = answer.get("prompt_eval_count").and_then(Value::as_i64);
    Ok(match tokens {
        Some(tokens) => all.with_usage(UsageDetails::new().with(UsageDetails::INPUT, tokens)),
        None => all,
    })
}

fn invalid(what: &str) -> Error {
    let text = format!("Ollama embeddings returned {what}.");
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

impl EmbeddingClient for OllamaEmbeddingClient {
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

impl fmt::Debug for OllamaEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OllamaEmbeddingClient")
            .field("model", &self.0.model)
            .field("service_url", &ShownUri(&self.0.connection.service_url))
            .finish_non_exhaustive()
    }
}
