//! The client.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::types::{Content, Error, ErrorKind, Result, UsageDetails};
use agent_framework_transport::TransportRequest;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};

use crate::answer::{self, Answer};
use crate::batches::batches;
use crate::builder::{Builder, NvidiaSettings};
use crate::connection::Connection;
use crate::request::{Request, Wishes, texts};

const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;
const JSON: HeaderValue = HeaderValue::from_static("application/json");

/// A client of the embedding models of NVIDIA NIM.
///
/// A clone is the same client. A long list goes out in several requests, one after the other. When one of them fails, the whole call
/// fails.
///
/// Options of NVIDIA go into [`EmbeddingOptions::with`]:
///
/// - `input_type`: `passage` for texts that you save, `query` for a question. Many models make other vectors for the two.
/// - `truncate`: `START` or `END` cut a text that is too long at this side, `NONE` refuses it. Without it the service shortens a text
///   itself, but it refuses one above 65,536 letters.
/// - `encoding_format` (`float` or `base64`) and `user`.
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
    model: String,
    connection: Connection,
}

impl NvidiaEmbeddingClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> Builder {
        Builder::default()
    }

    pub(crate) fn from_parts(model: String, connection: Connection) -> Self {
        Self(Arc::new(Inner { model, connection }))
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

    /// The model and the address, to save them. [`Builder::settings`] takes them again.
    #[must_use]
    pub fn settings(&self) -> NvidiaSettings {
        NvidiaSettings::new(self.model().to_owned(), self.service_url().to_owned())
    }

    async fn all(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        // Everything is checked before the first request costs something.
        let wishes = Wishes::new(options)?;
        let texts = texts(inputs)?;
        let mut out = Embeddings::default().with_options(options.clone());
        if texts.is_empty() {
            return Ok(out);
        }
        let model = options.model.as_deref().unwrap_or(self.model());
        if model.is_empty() {
            return Err(Error::new(ErrorKind::InvalidValue, "model is required"));
        }
        let mut usage: Option<UsageDetails> = None;
        for input in batches(&texts) {
            let request = Request {
                input,
                model,
                wishes: &wishes,
            };
            let body = serde_json::to_vec(&request)?;
            let answer = self.send(model, body, input.len()).await?;
            out.extend(answer.embeddings);
            if let Some(more) = answer.usage {
                *usage.get_or_insert_default() += &more;
            }
        }
        out.usage = usage;
        Ok(out)
    }

    async fn send(&self, model: &str, body: Vec<u8>, texts: usize) -> Result<Answer> {
        let mut request = TransportRequest::new(Method::POST, "embeddings", body);
        request.headers.insert(CONTENT_TYPE, JSON);
        request.headers.insert(ACCEPT, JSON);
        request.call.model = Some(model.into());
        let answer = self.0.connection.transport.send(request).await;
        let answer = answer.map_err(answer::failed)?;
        if !answer.status.is_success() {
            // The status says enough when the body breaks.
            let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
            return Err(answer::refused(answer.status, answer.headers, body.into()));
        }
        let body = answer.body.read(LONGEST_BODY).await;
        answer::read(&body.map_err(answer::failed)?, texts, model)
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
        EmbeddingClientInfo::new("nvidia")
            .url(self.service_url())
            .default_model(self.model())
    }
}

impl fmt::Debug for NvidiaEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NvidiaEmbeddingClient")
            .field("model", &self.0.model)
            .field("connection", &self.0.connection)
            .finish()
    }
}
