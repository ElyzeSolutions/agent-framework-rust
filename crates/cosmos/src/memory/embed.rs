//! Vectors for a search by meaning.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::embedding::{EmbeddingClientExt as _, EmbeddingOptions, Vector};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Environment};
use agent_framework_openai::client::AZURE_SCOPE;
use agent_framework_openai::embeddings::OpenAiEmbeddingClient;
use agent_framework_transport::{
    HttpTransport, Login, ScopedToken, Transport, TransportError, TransportRequest,
    TransportResponse,
};
use http::{HeaderMap, Uri};

use crate::TokenCredential;

/// The models take 8191 tokens, and no token is shorter than one byte.
const LONGEST_TEXT: usize = 8_000;
const TIME_LIMIT: Duration = Duration::from_secs(30);

/// Makes a vector from a text. The memories in the container must have vectors of the same model.
pub trait Embedder: Send + Sync {
    /// The vector of a text.
    fn embed<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Vec<f32>>>;
}

/// Makes vectors with a deployment in Microsoft Foundry.
pub struct FoundryEmbedder {
    transport: Arc<dyn Transport>,
    model: String,
    dimensions: u32,
}

/// The API of OpenAI at a resource.
struct OpenAiFolder(Arc<dyn Transport>);

impl Transport for OpenAiFolder {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        request.path = format!("openai/v1/{}", request.path);
        self.0.send(request)
    }

    fn server_address(&self) -> Option<&str> {
        self.0.server_address()
    }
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
        let folder = Arc::new(OpenAiFolder(transport));
        let token = ScopedToken::new(credential, AZURE_SCOPE);
        let login = Login::new(folder, HeaderMap::new()).with_token(Arc::new(token));
        Self {
            transport: Arc::new(login),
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

    async fn ask(&self, text: &str) -> Result<Vec<f32>> {
        let text = text
            .get(..text.floor_char_boundary(LONGEST_TEXT))
            .unwrap_or(text);
        // The transport knows the service and the login, so no variable of the process counts.
        let client = OpenAiEmbeddingClient::builder()
            .other_service("azure.ai.openai", "")
            .environment(Environment::empty())
            .transport(Arc::clone(&self.transport))
            .model(self.model.as_str())
            .build()?;
        let dimensions = usize::try_from(self.dimensions).unwrap_or(usize::MAX);
        let options = EmbeddingOptions::new().dimensions(dimensions);
        match client.embed_vector(text, &options).await? {
            Vector::F32(vector) if !vector.is_empty() => Ok(vector),
            _ => Err(Error::new(
                ErrorKind::IntegrationInvalidResponse,
                "The model service gave no vector.",
            )),
        }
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
