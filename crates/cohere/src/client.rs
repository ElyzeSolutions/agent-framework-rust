//! The client.

use std::fmt;
use std::slice;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    Embedding, EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings, Vector,
};
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Content, Error, ErrorKind, Result, UsageDetails};
use agent_framework_transport::TransportRequest;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};

use crate::MOST_INPUTS;
use crate::answer::{self, Answer};
use crate::builder::{Builder, Cohere, Foundry};
use crate::connection::Connection;
use crate::input::{Input, Request, Wishes, input};

const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;
const JSON: HeaderValue = HeaderValue::from_static("application/json");

/// A client of the embedding models of Cohere.
///
/// A clone is the same client. [`embed`](EmbeddingClient::embed) makes one vector of each text and of each image. An image must be
/// inside of the content, as `Content::data` makes it. [`embed_combined`](Self::embed_combined) makes one vector of several parts.
///
/// Options of Cohere go into [`EmbeddingOptions::with`]:
///
/// - `input_type`: `search_document` (the default), `search_query`, `classification`, `clustering` or `image`.
/// - `truncate`: `NONE`, `START` or `END`, for a text that is too long.
/// - `max_tokens`: the most tokens of one input.
///
/// ```no_run
/// use agent_framework_cohere::CohereEmbeddingClient;
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
///
/// # async fn example() -> Result<(), agent_framework_core::types::Error> {
/// // The key comes from COHERE_API_KEY.
/// let client = CohereEmbeddingClient::builder().model("embed-v4.0").build()?;
/// let question = EmbeddingOptions::new().with("input_type", "search_query");
/// let vector = client.embed_one("Where is the red bicycle?", &question).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct CohereEmbeddingClient(Arc<Inner>);

struct Inner {
    provider: &'static str,
    model: String,
    connection: Connection,
}

impl CohereEmbeddingClient {
    /// Starts to make a client for the service of Cohere.
    #[must_use]
    pub fn builder() -> Builder<Cohere> {
        Builder::new()
    }

    /// Starts to make a client for a model of Cohere in Microsoft Foundry.
    #[must_use]
    pub fn foundry() -> Builder<Foundry> {
        Builder::new()
    }

    pub(crate) fn from_parts(
        provider: &'static str,
        model: String,
        connection: Connection,
    ) -> Self {
        Self(Arc::new(Inner {
            provider,
            model,
            connection,
        }))
    }

    /// The model for a request that names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The address of the service.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.url
    }

    /// Makes one vector of each list of parts, for example of a photo with its title.
    ///
    /// # Errors
    ///
    /// A list is empty, a part is no text and no image, or the service fails.
    pub async fn embed_combined(
        &self,
        inputs: &[Vec<Content>],
        options: &EmbeddingOptions,
    ) -> Result<Embeddings> {
        self.all(inputs.iter().map(Vec::as_slice), options).await
    }

    async fn all<'a>(
        &self,
        inputs: impl Iterator<Item = &'a [Content]> + Send,
        options: &EmbeddingOptions,
    ) -> Result<Embeddings> {
        options.check()?;
        // All inputs are checked before the first request costs something.
        let inputs = inputs.enumerate();
        let inputs: Vec<_> = inputs
            .map(|(index, contents)| input(contents, index))
            .collect::<Result<_>>()?;
        let mut out = Embeddings::default().with_options(options.clone());
        if inputs.is_empty() {
            return Ok(out);
        }
        let model = options.model.as_deref().unwrap_or(self.model());
        if model.is_empty() {
            return Err(Error::new(ErrorKind::InvalidValue, "model is required"));
        }
        let default_type = "search_document".into();
        let wishes = Wishes::new(options, &default_type);
        let mut tokens: Option<i64> = None;
        for inputs in inputs.chunks(MOST_INPUTS) {
            let request = Request {
                model,
                inputs,
                wishes: &wishes,
            };
            let body = serde_json::to_vec(&request)?;
            let answer = self.send(model, body, inputs).await?;
            let vectors = answer.vectors.into_iter();
            out.extend(vectors.map(|vector| Embedding::new(Vector::F32(vector)).model(model)));
            if let Some(more) = answer.tokens {
                tokens = Some(tokens.unwrap_or_default().saturating_add(more));
            }
        }
        Ok(match tokens {
            Some(tokens) => out.with_usage(UsageDetails::new().with(UsageDetails::INPUT, tokens)),
            None => out,
        })
    }

    async fn send(&self, model: &str, body: Vec<u8>, inputs: &[Input<'_>]) -> Result<Answer> {
        let mut request = TransportRequest::new(Method::POST, "v2/embed", body);
        request.headers.insert(CONTENT_TYPE, JSON);
        request.headers.insert(ACCEPT, JSON);
        request.call.model = Some(model.into());
        mark_feature_used(features::COHERE);
        let answer = self.0.connection.transport.send(request).await;
        let answer = answer.map_err(answer::failed)?;
        if !answer.status.is_success() {
            // The status says enough when the body breaks.
            let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
            return Err(answer::refused(answer.status, answer.headers, body.into()));
        }
        let body = answer.body.read(LONGEST_BODY).await;
        answer::read(&body.map_err(answer::failed)?, inputs.len())
    }
}

impl EmbeddingClient for CohereEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.all(inputs.iter().map(slice::from_ref), options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::new(self.0.provider)
            .url(self.service_url())
            .default_model(self.model())
    }
}

impl fmt::Debug for CohereEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CohereEmbeddingClient")
            .field("provider", &self.0.provider)
            .field("model", &self.0.model)
            .field("connection", &self.0.connection)
            .finish()
    }
}
