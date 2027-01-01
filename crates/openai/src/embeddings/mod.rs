//! The client of the Embeddings API: texts become vectors. It works at `OpenAI`, at Azure, or at another service with the same API.

mod answer;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings,
};
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use bytes::Bytes;
use http::header::{ACCEPT, HeaderValue};
use serde::Serialize;
use serde_json::Value;

use crate::client::{Api, ClientBuilder, Sender, Service};
use crate::errors::of_service;
use crate::request::OpenAi;
use crate::request::item::not_empty;

/// The settings of the Embeddings API.
static EMBEDDINGS: Api = Api {
    openai_models: &["OPENAI_EMBEDDING_MODEL", "OPENAI_MODEL"],
    azure_models: &["AZURE_OPENAI_EMBEDDING_MODEL", "AZURE_OPENAI_MODEL"],
    azure_version: "2024-10-21",
    by_deployment: true,
};

/// A client of the Embeddings API.
///
/// A clone is the same client. All inputs of a call go out in one request, so the limits of the service for one request count.
///
/// These options go into [`EmbeddingOptions::with`]:
///
/// - `encoding_format`: `base64` (the default) or `float`. The vectors are the same, but `base64` is a much shorter answer. Use `float`
///   for a service that does not know the other form.
/// - `user`: a name for the person at the end, so that the service can find misuse.
/// - `extra_headers`, `extra_query` and `timeout` (in seconds) are about this one request, as for the other clients.
///
/// The client does not send another option. A service with more options needs an [`EmbeddingDialect`].
///
/// ```no_run
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
/// use agent_framework_openai::embeddings::OpenAiEmbeddingClient;
///
/// # async fn run() -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from OPENAI_EMBEDDING_MODEL or OPENAI_MODEL, and OPENAI_API_KEY.
/// let client = OpenAiEmbeddingClient::from_environment()?;
/// let options = EmbeddingOptions::new().dimensions(256);
/// let vector = client.embed_vector("When does the shop open?", &options).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OpenAiEmbeddingClient(Arc<Inner>);

struct Inner {
    sender: Sender,
    dialect: Arc<dyn EmbeddingDialect>,
}

/// Changes requests and errors for a service that speaks this API with differences. Each method has the behavior of `OpenAI` as its
/// default.
pub trait EmbeddingDialect: Send + Sync {
    /// Changes the fields of the request, for example to add an option that only this service has. `fields` has all of them but the
    /// inputs.
    ///
    /// # Errors
    ///
    /// The service cannot take one of the options. Then nothing is sent.
    fn fields(&self, options: &EmbeddingOptions, fields: &mut JsonMap) -> Result<()> {
        let _ = (options, fields);
        Ok(())
    }

    /// Changes an error of the service or of the connection, for example its text.
    fn explain(&self, error: Error) -> Error {
        error
    }
}

impl EmbeddingDialect for OpenAi {}

/// What a builder has only for the Embeddings API.
#[derive(Default)]
pub struct EmbeddingsApi {
    dialect: Option<Arc<dyn EmbeddingDialect>>,
}

/// Makes an [`OpenAiEmbeddingClient`].
pub type OpenAiEmbeddingClientBuilder = ClientBuilder<EmbeddingsApi>;

impl OpenAiEmbeddingClientBuilder {
    /// Changes requests and errors for a service that speaks this API in its own way.
    #[must_use]
    pub fn dialect(mut self, dialect: impl EmbeddingDialect + 'static) -> Self {
        self.own.dialect = Some(Arc::new(dialect));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiEmbeddingClient> {
        let (sender, own) = self.connect(&EMBEDDINGS)?;
        Ok(OpenAiEmbeddingClient(Arc::new(Inner {
            sender,
            dialect: own.dialect.unwrap_or_else(|| Arc::new(OpenAi)),
        })))
    }
}

impl OpenAiEmbeddingClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> OpenAiEmbeddingClientBuilder {
        OpenAiEmbeddingClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// A setting is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The settings that the client found. There is no key in them.
    #[must_use]
    pub fn service(&self) -> &Service {
        &self.0.sender.service
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.service().model.as_deref()
    }

    /// The address of the service with a slash at the end. A transport of your program knows it alone: then this is `Unknown`.
    #[must_use]
    pub fn service_url(&self) -> &str {
        self.service().url.as_deref().unwrap_or("Unknown")
    }
}

/// The body of a request.
#[derive(Serialize)]
struct Body<'a> {
    #[serde(flatten)]
    fields: &'a JsonMap,
    input: &'a [&'a str],
}

impl Inner {
    async fn embed(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        options.check()?;
        let texts = texts(inputs)?;
        if texts.is_empty() {
            return Ok(Embeddings::default().with_options(options.clone()));
        }
        let own = not_empty(options.model.as_deref());
        let model = own.or(self.sender.service.model.as_deref());
        let model =
            model.ok_or_else(|| Error::new(ErrorKind::InvalidValue, "model is required"))?;
        let mut fields = fields(model, options);
        self.dialect.fields(options, &mut fields)?;
        // A dialect can take another model. The address and the vectors must name the one that works.
        let model = not_empty(fields.get("model").and_then(Value::as_str)).unwrap_or(model);
        let body = Body {
            fields: &fields,
            input: &texts,
        };
        let body = serde_json::to_vec(&body)?;
        let answer = self.send(model, body, options).await;
        let answer = answer.map_err(|error| of_service(error, "make the embeddings"));
        let answer = answer.and_then(|body| answer::read(&body, texts.len(), model));
        let answer = answer.map_err(|error| self.dialect.explain(error))?;
        Ok(answer.with_options(options.clone()))
    }

    async fn send(&self, model: &str, body: Vec<u8>, options: &EmbeddingOptions) -> Result<Bytes> {
        let extra = &options.additional_properties;
        let mut request = self.sender.post("embeddings", Some(model), body, extra)?;
        let json = HeaderValue::from_static("application/json");
        request.headers.entry(ACCEPT).or_insert(json);
        self.sender.body(self.sender.send(request).await?).await
    }
}

fn texts(inputs: &[Content]) -> Result<Vec<&str>> {
    let text = |(index, input): (usize, _)| {
        Content::as_text(input).ok_or_else(|| {
            let kind = input.type_name();
            let text =
                format!("This API embeds only text, but the input at index {index} is '{kind}'.");
            Error::new(ErrorKind::InvalidValue, text)
        })
    };
    inputs.iter().enumerate().map(text).collect()
}

fn fields(model: &str, options: &EmbeddingOptions) -> JsonMap {
    let open = |name: &str| {
        let value = options.additional_properties.get(name)?;
        let is_set = !value.is_null() && value.as_str() != Some("");
        is_set.then(|| value.clone())
    };
    let fields = [
        ("model", Some(model.into())),
        ("dimensions", options.dimensions.map(Value::from)),
        // The package of OpenAI for Python asks for this form too.
        (
            "encoding_format",
            open("encoding_format").or_else(|| Some("base64".into())),
        ),
        ("user", open("user")),
    ];
    let fields = fields.into_iter();
    fields
        .filter_map(|(name, value)| Some((name.to_owned(), value?)))
        .collect()
}

impl EmbeddingClient for OpenAiEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.0.embed(inputs, options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        let service = self.service();
        let mut info = EmbeddingClientInfo::new(service.provider);
        info.url.clone_from(&service.url);
        info.default_model.clone_from(&service.model);
        info
    }
}

impl fmt::Debug for OpenAiEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OpenAiEmbeddingClient")
            .field(self.service())
            .finish()
    }
}
