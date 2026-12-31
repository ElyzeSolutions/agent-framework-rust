//! Vectors from the Titan models.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    Embedding, EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings, Vector,
};
use agent_framework_core::types::{Content, Error, ErrorKind, Result, UsageDetails};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use serde_json::{Value, json};

use crate::client::{Buildable, Builder, Connection};

/// How many requests run at the same time for one list of texts. The service takes only one text in a request.
const AT_ONCE: usize = 16;

/// A client of the Titan embedding models on Amazon Bedrock.
///
/// The option `normalize` of the models goes into the options as `EmbeddingOptions::new().with("normalize", true)`.
///
/// ```no_run
/// use agent_framework_bedrock::BedrockEmbeddingClient;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// let client = BedrockEmbeddingClient::builder().model("amazon.titan-embed-text-v2:0").build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct BedrockEmbeddingClient(Arc<Inner>);

struct Inner {
    model: String,
    connection: Connection,
}

impl BedrockEmbeddingClient {
    /// Starts to make a client. The settings are the same as for the chat client, and the model is in `BEDROCK_EMBEDDING_MODEL`.
    #[must_use]
    pub fn builder() -> Builder<Self> {
        Builder::new()
    }

    /// The model for a request that names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The region that the requests go to.
    #[must_use]
    pub fn region(&self) -> &str {
        &self.0.connection.region
    }

    /// The address of the service.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.url
    }

    async fn all(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        options.check()?;
        let empty = Embeddings::default().with_options(options.clone());
        let model = options.model.as_deref().unwrap_or(&self.0.model);
        if inputs.is_empty() {
            return Ok(empty);
        }
        if model.is_empty() {
            return Err(Error::new(ErrorKind::InvalidValue, "model is required"));
        }
        // All inputs are checked before the first request costs something.
        let bodies: Result<Vec<_>> = inputs.iter().map(|input| body(input, options)).collect();
        let answers = bodies?.into_iter().map(|body| self.one(model, body));
        let answers: Vec<_> = stream::iter(answers)
            .buffered(AT_ONCE)
            .try_collect()
            .await?;
        let tokens = answers.iter().map(|(_, tokens)| *tokens);
        let tokens = tokens.fold(0, i64::saturating_add);
        let mut out = empty;
        out.extend(answers.into_iter().map(|(embedding, _)| embedding));
        Ok(if tokens > 0 {
            out.with_usage(UsageDetails::new().with(UsageDetails::INPUT, tokens))
        } else {
            out
        })
    }

    async fn one(&self, model: &str, body: Vec<u8>) -> Result<(Embedding, i64)> {
        let answer = self.0.connection.invoke(model, body).await?;
        let answer: Value = serde_json::from_slice(&answer).map_err(|error| {
            unreadable("Bedrock embedding response is not JSON.").with_source(error)
        })?;
        let vector = answer.get("embedding").and_then(Value::as_array);
        let vector: Option<Vec<f64>> = vector
            .filter(|vector| !vector.is_empty())
            .and_then(|vector| vector.iter().map(Value::as_f64).collect());
        let vector = vector
            .ok_or_else(|| unreadable("Bedrock embedding response has no list of numbers."))?;
        // The models work with 32 bit. The service sends the numbers with more digits than they have.
        let vector = Vector::F64(vector).to_f32().ok_or_else(|| {
            unreadable("Bedrock embedding response has a number that is too large for a vector.")
        })?;
        let tokens = answer.get("inputTextTokenCount").and_then(Value::as_i64);
        let embedding = Embedding::new(Vector::F32(vector)).model(model);
        Ok((embedding, tokens.unwrap_or_default()))
    }
}

fn body(input: &Content, options: &EmbeddingOptions) -> Result<Vec<u8>> {
    let text = input.as_text().ok_or_else(|| {
        let text = format!(
            "The Bedrock embedding client takes only texts, not a content of the type '{}'.",
            input.type_name()
        );
        Error::new(ErrorKind::InvalidType, text)
    })?;
    let mut body = json!({"inputText": text});
    if let Value::Object(body) = &mut body {
        if let Some(dimensions) = options.dimensions {
            body.insert("dimensions".to_owned(), dimensions.into());
        }
        let normalize = options.additional_properties.get("normalize");
        if let Some(normalize) = normalize.filter(|value| !value.is_null()) {
            body.insert("normalize".to_owned(), normalize.clone());
        }
    }
    Ok(serde_json::to_vec(&body)?)
}

impl EmbeddingClient for BedrockEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.all(inputs, options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::new(crate::PROVIDER)
            .url(self.service_url())
            .default_model(self.model())
    }
}

impl Buildable for BedrockEmbeddingClient {
    const MODEL: &'static str = "embedding_model";

    fn from_parts(connection: Connection, model: Option<String>) -> Result<Self> {
        let model = model.ok_or_else(|| {
            let text = "Required setting 'embedding_model' was not provided. Set it via the 'model' parameter or the \
                        'BEDROCK_EMBEDDING_MODEL' environment variable.";
            Error::new(ErrorKind::SettingNotFound, text)
        })?;
        Ok(Self(Arc::new(Inner { model, connection })))
    }
}

impl fmt::Debug for BedrockEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BedrockEmbeddingClient")
            .field("model", &self.0.model)
            .field("connection", &self.0.connection)
            .finish()
    }
}

fn unreadable(text: &str) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}
