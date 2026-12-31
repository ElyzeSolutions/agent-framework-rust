//! Vectors for a search by meaning.

use std::error::Error as StdError;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{HttpTransport, Transport, TransportRequest};
use http::header::{AUTHORIZATION, CONTENT_TYPE};
use http::{HeaderValue, Method, Uri};
use serde::Deserialize;
use serde_json::json;

use crate::TokenCredential;

const MODEL_SCOPE: &str = "https://cognitiveservices.azure.com/.default";
/// The models take 8191 tokens, and no token is shorter than one byte.
const LONGEST_TEXT: usize = 8_000;
const LONGEST_ANSWER: usize = 4 * 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(30);

/// Makes a vector from a text. The memories in the container must have vectors of the same model.
pub trait Embedder: Send + Sync {
    /// The vector of a text.
    fn embed<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<f32>>>;
}

/// Makes vectors with a deployment in Microsoft Foundry.
pub struct FoundryEmbedder {
    transport: Arc<dyn Transport>,
    credential: Arc<dyn TokenCredential>,
    model: String,
    dimensions: u32,
}

#[derive(Deserialize)]
struct Answer {
    data: Vec<Vector>,
}

#[derive(Deserialize)]
struct Vector {
    embedding: Vec<f32>,
}

impl FoundryEmbedder {
    /// Uses the resource at this address. It can be the address of a project.
    ///
    /// # Errors
    ///
    /// The address is not a URL.
    pub fn connect(
        endpoint: &str,
        model: impl Into<String>,
        credential: Arc<dyn TokenCredential>,
    ) -> Result<Self> {
        let wrong = || {
            let text = "The address of the model service is not possible.";
            Error::new(ErrorKind::InvalidValue, text)
        };
        let address: Uri = endpoint.parse().map_err(|_| wrong())?;
        let (Some(scheme), Some(host)) = (address.scheme(), address.authority()) else {
            return Err(wrong());
        };
        let transport = HttpTransport::new(&format!("{scheme}://{host}"))
            .map_err(|error| wrong().with_source(error))?;
        Ok(Self::over(Arc::new(transport), model, credential))
    }

    /// Uses a transport of the program. Its address is the resource, without a path.
    pub fn over(
        transport: Arc<dyn Transport>,
        model: impl Into<String>,
        credential: Arc<dyn TokenCredential>,
    ) -> Self {
        Self {
            transport,
            credential,
            model: model.into(),
            dimensions: super::containers::DIMENSIONS,
        }
    }

    /// The length of the vectors. The default is 1536.
    #[must_use]
    pub fn with_dimensions(mut self, dimensions: u32) -> Self {
        self.dimensions = dimensions;
        self
    }

    async fn ask(&self, text: &str) -> Result<Vec<f32>, Box<dyn StdError + Send + Sync>> {
        let text = text
            .get(..text.floor_char_boundary(LONGEST_TEXT))
            .unwrap_or(text);
        let body = json!({ "model": self.model, "input": [text], "dimensions": self.dimensions });
        let body = body.to_string();
        let mut request = TransportRequest::new(Method::POST, "openai/v1/embeddings", body);
        let token = self.credential.token(MODEL_SCOPE).await?;
        let mut token = HeaderValue::from_str(&format!("Bearer {token}"))?;
        token.set_sensitive(true);
        request.headers.insert(AUTHORIZATION, token);
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(CONTENT_TYPE, json);
        let answer = self.transport.send(request).await?;
        if !answer.status.is_success() {
            return Err(format!(
                "The model service answered with the status {}.",
                answer.status
            )
            .into());
        }
        let answer: Answer = serde_json::from_slice(&answer.body.read(LONGEST_ANSWER).await?)?;
        let first = answer
            .data
            .into_iter()
            .next()
            .map(|vector| vector.embedding);
        first
            .filter(|vector| !vector.is_empty())
            .ok_or_else(|| "The model service gave no vector.".into())
    }
}

impl Embedder for FoundryEmbedder {
    fn embed<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<f32>>> {
        Box::pin(async move {
            let failed = "The text for the search in the memory has no vector.";
            match tokio::time::timeout(TIME_LIMIT, self.ask(text)).await {
                Ok(Ok(vector)) => Ok(vector),
                Ok(Err(error)) => {
                    Err(Error::new(ErrorKind::Integration, failed).with_source(error))
                }
                Err(late) => Err(Error::new(ErrorKind::TimedOut, failed).with_source(late)),
            }
        })
    }
}
